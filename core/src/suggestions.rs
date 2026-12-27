use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser, Tree};

use crate::model::{SuggestionDto, SuggestionEdit, TextRange, WarningCategory};
use crate::util::LineIndex;

const MAX_ANALYZED_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisResult {
    pub suggestions: Vec<SuggestionDto>,
    pub parse_error: bool,
    pub too_large: bool,
}

static MACRO_CONDITION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*#\s*(?:if|ifdef|ifndef|elif)\b").expect("valid preproc regex")
});
static INTEGER_LITERAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(0[xX][0-9a-fA-F']+|0[bB][01']+|[0-9']+)([uUlLzZ]*)$")
        .expect("valid integer literal regex")
});

const STD_NAMES: &[&str] = &[
    "array",
    "vector",
    "deque",
    "list",
    "forward_list",
    "map",
    "multimap",
    "set",
    "multiset",
    "unordered_map",
    "unordered_set",
    "stack",
    "queue",
    "priority_queue",
    "pair",
    "tuple",
    "string",
    "wstring",
    "string_view",
    "basic_string",
    "bitset",
    "span",
    "valarray",
    "cout",
    "cin",
    "cerr",
    "clog",
    "endl",
    "flush",
    "getline",
    "ifstream",
    "ofstream",
    "fstream",
    "stringstream",
    "istringstream",
    "ostringstream",
    "sort",
    "stable_sort",
    "find",
    "find_if",
    "count",
    "count_if",
    "max",
    "min",
    "swap",
    "reverse",
    "unique",
    "accumulate",
    "iota",
    "lower_bound",
    "upper_bound",
    "binary_search",
    "next_permutation",
    "min_element",
    "max_element",
    "fill",
    "copy",
    "transform",
    "remove",
    "remove_if",
    "erase",
    "begin",
    "end",
    "size",
    "data",
    "move",
    "forward",
    "optional",
    "variant",
    "function",
    "thread",
    "mutex",
    "lock_guard",
    "make_unique",
    "make_shared",
    "unique_ptr",
    "shared_ptr",
    "weak_ptr",
    "size_t",
    "ptrdiff_t",
    "numeric_limits",
    "filesystem",
    "chrono",
    "to_string",
    "stoi",
    "stod",
    "abs",
    "sqrt",
    "pow",
    "complex",
    "regex",
];

fn new_parser() -> Parser {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_cpp::LANGUAGE.into())
        .expect("tree-sitter-cpp grammar loads");
    parser
}

fn parse(parser: &mut Parser, text: &str) -> Option<Tree> {
    parser.parse(text, None)
}

fn text<'a>(node: Node, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or("")
}

fn bytes_trimmed(node: Node, source: &[u8]) -> (usize, usize) {
    let raw = text(node, source);
    let start = node.start_byte();
    let trimmed_end = raw.trim_end_matches(['\n', '\r', ' ', '\t']).len() + start;
    (start, trimmed_end)
}

fn to_range(index: &LineIndex, start: usize, end: usize) -> TextRange {
    TextRange {
        start: index.position(start),
        end: index.position(end.max(start)),
    }
}

fn for_each<'tree>(node: Node<'tree>, f: &mut impl FnMut(Node<'tree>)) {
    f(node);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        for_each(child, f);
    }
}

fn has_unsafe_nodes(node: Node) -> bool {
    let mut unsafe_found = false;
    for_each(node, &mut |n| {
        let kind = n.kind();
        if kind == "comment" || kind == "ERROR" || kind.starts_with("preproc_") {
            unsafe_found = true;
        }
    });
    unsafe_found
}

fn has_unsafe_macro_descendants(node: Node) -> bool {
    let mut found = false;
    let self_id = node.id();
    for_each(node, &mut |n| {
        if n.id() == self_id {
            return;
        }
        let kind = n.kind();
        if kind == "comment"
            || kind == "ERROR"
            || kind == "preproc_if"
            || kind == "preproc_ifdef"
            || kind == "preproc_elif"
            || kind == "preproc_else"
        {
            found = true;
        }
    });
    found
}

fn ancestor_kinds(node: Node) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    let mut current = node.parent();
    while let Some(parent) = current {
        kinds.push(parent.kind());
        current = parent.parent();
    }
    kinds
}

fn is_under_conditional_preproc(node: Node) -> bool {
    ancestor_kinds(node).into_iter().any(|kind| {
        kind == "preproc_if"
            || kind == "preproc_ifdef"
            || kind == "preproc_elif"
            || kind == "preproc_else"
    })
}

fn is_header_file(file_path: Option<&str>) -> bool {
    file_path
        .map(|p| {
            let lower = p.to_ascii_lowercase();
            [".h", ".hpp", ".hh", ".hxx"]
                .iter()
                .any(|suffix| lower.ends_with(suffix))
        })
        .unwrap_or(false)
}

fn in_conditional_line(source: &str, name: &str) -> bool {
    source.lines().any(|line| {
        MACRO_CONDITION_RE.is_match(line)
            && line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| word == name)
    })
}

fn parse_fragment(parser: &mut Parser, source: &str) -> Option<Tree> {
    let tree = parse(parser, source)?;
    (!tree.root_node().has_error()).then_some(tree)
}

fn identifier_uses(
    root: Node,
    source: &[u8],
    name: &str,
    exclude_start: usize,
    exclude_end: usize,
) -> usize {
    let mut count = 0;
    for_each(root, &mut |n| {
        if !matches!(n.kind(), "identifier" | "type_identifier") {
            return;
        }
        if n.start_byte() >= exclude_start && n.end_byte() <= exclude_end {
            return;
        }
        if text(n, source) == name {
            count += 1;
        }
    });
    count
}

fn is_type_alias_fragment(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.contains('#')
        || trimmed.contains("__attribute__")
        || trimmed.contains("__declspec")
        || trimmed.contains("[[")
    {
        return false;
    }
    let mut parser = new_parser();
    parse_fragment(
        &mut parser,
        &format!("using __cppeditor_type_probe = {trimmed};"),
    )
    .map(|tree| {
        tree.root_node()
            .named_child(0)
            .map(|n| n.kind() == "alias_declaration")
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

fn is_constant_fragment(value: &str) -> Option<bool> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains('#') {
        return None;
    }
    let snippet = format!("auto __cppeditor_const_probe = ({trimmed});");
    let mut parser = new_parser();
    let tree = parse_fragment(&mut parser, &snippet)?;
    let mut allowed = true;
    let mut has_operator = false;
    let mut has_literal = false;
    for_each(tree.root_node(), &mut |n| match n.kind() {
        "number_literal" | "char_literal" | "string_literal" => has_literal = true,
        "true" | "false" | "null_literal" => has_literal = true,
        "binary_expression"
        | "unary_expression"
        | "parenthesized_expression"
        | "conditional_expression" => has_operator = true,
        "identifier" => {
            let name = n.utf8_text(snippet.as_bytes()).unwrap_or("");
            if name != "__cppeditor_const_probe" {
                allowed = false;
            }
        }
        "qualified_identifier"
        | "call_expression"
        | "field_expression"
        | "subscript_expression"
        | "new_expression"
        | "delete_expression"
        | "lambda_expression"
        | "compound_expression"
        | "compound_literal_expression"
        | "sizeof_expression"
        | "type_identifier"
        | "cast_expression"
        | "user_defined_literal" => allowed = false,
        _ => {}
    });
    if !allowed || !has_literal {
        return Some(false);
    }
    let _ = has_operator;
    Some(true)
}

fn function_like_expression_is_safe(parser: &mut Parser, value: &str, params: &[String]) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains('#') {
        return false;
    }
    let snippet = format!("auto __cppeditor_call_probe = ({trimmed});");
    let Some(tree) = parse_fragment(parser, &snippet) else {
        return false;
    };
    let mut safe = true;
    for_each(tree.root_node(), &mut |n| {
        if !safe {
            return;
        }
        match n.kind() {
            "compound_statement"
            | "if_statement"
            | "for_statement"
            | "while_statement"
            | "switch_statement"
            | "return_statement"
            | "assignment_expression"
            | "update_expression"
            | "lambda_expression"
            | "throw_statement"
            | "goto_statement"
            | "labeled_statement"
            | "sizeof_expression"
            | "alignof_expression"
            | "typeof_expression"
            | "type_identifier"
            | "preproc_def"
            | "preproc_function_def" => {
                safe = false;
            }
            "identifier" => {
                let name = n.utf8_text(snippet.as_bytes()).unwrap_or("");
                // Allow macro parameters, and identifiers that are explicitly std::-qualified.
                if name == "__cppeditor_call_probe" || params.iter().any(|p| p == name) {
                    return;
                }
                let mut qualified_std = false;
                let mut current = n.parent();
                while let Some(parent) = current {
                    if parent.kind() == "qualified_identifier" {
                        let parent_text = parent.utf8_text(snippet.as_bytes()).unwrap_or("");
                        if parent_text.starts_with("std::") {
                            qualified_std = true;
                        }
                        break;
                    }
                    current = parent.parent();
                }
                if !qualified_std {
                    safe = false;
                }
            }
            _ => {}
        }
    });
    safe
}

fn std_candidates(root: Node, source: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for_each(root, &mut |n| {
        if !matches!(n.kind(), "identifier" | "type_identifier") {
            return;
        }
        let name = text(n, source);
        if STD_NAMES.contains(&name) && !found.iter().any(|f: &String| f == name) {
            found.push(name.to_string());
        }
    });
    found.truncate(8);
    found
}

fn known_sequence_container_type(type_text: &str) -> bool {
    let lower = type_text.to_ascii_lowercase();
    [
        "vector",
        "array",
        "deque",
        "string",
        "basic_string",
        "valarray",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        && !lower.contains("map")
}

fn declarator_is_named(node: Node, source: &[u8], name: &str) -> bool {
    if node.kind() == "identifier" {
        return text(node, source) == name;
    }
    // init_declarator / pointer_declarator / reference_declarator all nest the actual
    // name under their "declarator" field. Following that field avoids mistaking an
    // identifier inside the initializer for the declaration's name.
    node.child_by_field_name("declarator")
        .map(|inner| declarator_is_named(inner, source, name))
        .unwrap_or(false)
}

fn container_declaration_in_function(
    function: Node,
    source: &[u8],
    container: &str,
) -> Option<String> {
    let mut found: Option<String> = None;
    for_each(function, &mut |n| {
        if found.is_some() || n.kind() != "declaration" {
            return;
        }
        let Some(type_node) = n.child_by_field_name("type") else {
            return;
        };
        let Some(declarator) = n.child_by_field_name("declarator") else {
            return;
        };
        if declarator_is_named(declarator, source, container) {
            found = Some(text(type_node, source).to_string());
        }
    });
    found
}

fn single_statement_bool_return(node: Node) -> Option<bool> {
    match node.kind() {
        "return_statement" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                match child.kind() {
                    "true" => return Some(true),
                    "false" => return Some(false),
                    _ => {}
                }
            }
            None
        }
        "compound_statement" => {
            let mut cursor = node.walk();
            let children: Vec<Node> = node
                .named_children(&mut cursor)
                .filter(|c| c.kind() != "comment")
                .collect();
            if children.len() == 1 {
                single_statement_bool_return(children[0])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn else_branch<'tree>(else_node: Node<'tree>) -> Option<Node<'tree>> {
    let mut cursor = else_node.walk();
    let result = else_node
        .named_children(&mut cursor)
        .find(|c| c.kind() != "comment");
    result
}

fn condition_value<'tree>(if_node: Node<'tree>) -> Option<Node<'tree>> {
    let condition = if_node.child_by_field_name("condition")?;
    if condition.kind() == "condition_clause" {
        let value = condition.child_by_field_name("value")?;
        if value.kind() == "declaration" {
            None
        } else {
            Some(value)
        }
    } else if condition.kind() == "declaration" {
        None
    } else {
        Some(condition)
    }
}

fn condition_is_simple(if_node: Node, source: &[u8]) -> bool {
    let Some(condition) = if_node.child_by_field_name("condition") else {
        return false;
    };
    let condition_text = text(condition, source);
    !condition_text.contains(';') && !condition_text.contains("[[")
}

fn last_named_statement(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .last()
}

fn branch_always_exits(node: Node) -> bool {
    match node.kind() {
        "return_statement" | "throw_statement" => true,
        "compound_statement" => last_named_statement(node)
            .map(|last| last.kind() == "return_statement" || last.kind() == "throw_statement")
            .unwrap_or(false),
        _ => false,
    }
}

fn parse_integer_literal(literal: &str) -> Option<u64> {
    let trimmed = literal.trim();
    let captures = INTEGER_LITERAL_RE.captures(trimmed)?;
    let digits = captures.get(1)?.as_str().replace('\'', "");
    let (radix, digits) = if let Some(rest) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = digits
        .strip_prefix("0b")
        .or_else(|| digits.strip_prefix("0B"))
    {
        (2, rest)
    } else if digits.len() > 1 && digits.starts_with('0') {
        (8, digits.trim_start_matches('0'))
    } else {
        (10, digits.as_str())
    };
    if digits.is_empty() {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

struct Context<'a> {
    source: &'a str,
    bytes: &'a [u8],
    index: LineIndex,
    version: u32,
    file_path: Option<&'a str>,
    suggestions: Vec<SuggestionDto>,
}

impl<'a> Context<'a> {
    fn add(
        &mut self,
        rule_id: &str,
        title: impl Into<String>,
        message: impl Into<String>,
        explanation: impl Into<String>,
        category: WarningCategory,
        highlight: (usize, usize),
        edit: Option<(usize, usize, String)>,
        auto_applicable: bool,
    ) {
        let id = format!(
            "local:{rule_id}:{}:{}:{}",
            self.version, highlight.0, highlight.1
        );
        if self.suggestions.iter().any(|s| s.id == id) {
            return;
        }
        self.suggestions.push(SuggestionDto {
            id,
            rule_id: rule_id.to_string(),
            title: title.into(),
            message: message.into(),
            explanation: explanation.into(),
            category,
            source: "local".to_string(),
            range: to_range(&self.index, highlight.0, highlight.1),
            edit: edit.map(|(start, end, new_text)| SuggestionEdit {
                range: to_range(&self.index, start, end),
                new_text,
            }),
            auto_applicable,
            doc_version: self.version,
        });
    }
}

fn suggest_bool_returns(if_node: Node, ctx: &mut Context) {
    let Some(alternative) = if_node.child_by_field_name("alternative") else {
        return;
    };
    let Some(branch_true) = else_branch(alternative) else {
        return;
    };
    let Some(consequence) = if_node.child_by_field_name("consequence") else {
        return;
    };
    if has_unsafe_nodes(if_node) || !condition_is_simple(if_node, ctx.bytes) {
        return;
    }
    let Some(condition) = condition_value(if_node) else {
        return;
    };
    let cond_text = text(condition, ctx.bytes).trim();
    if cond_text.contains(';') {
        return;
    }
    let Some(consequence_bool) = single_statement_bool_return(consequence) else {
        return;
    };
    let Some(alternative_bool) = single_statement_bool_return(branch_true) else {
        return;
    };
    let replacement = if consequence_bool && !alternative_bool {
        format!("return static_cast<bool>({cond_text});")
    } else if !consequence_bool && alternative_bool {
        format!("return !static_cast<bool>({cond_text});")
    } else {
        return;
    };
    ctx.add(
        "S1",
        "合并布尔返回",
        format!("`if/else` 只返回 true/false，可直接写成 `{replacement}`。"),
        "三行分支被压成一条 return，条件只求值一次，意图更直接。显式 static_cast<bool> 也兼容只提供显式 bool 转换的类型。",
        WarningCategory::Simplify,
        (if_node.start_byte(), if_node.end_byte()),
        Some((if_node.start_byte(), if_node.end_byte(), replacement)),
        true,
    );
}

fn subscript_direct_info<'tree>(subscript: Node<'tree>, source: &[u8]) -> Option<(String, String)> {
    let argument = subscript.child_by_field_name("argument")?;
    if argument.kind() != "identifier" {
        return None;
    }
    let indices = subscript.child_by_field_name("indices")?;
    let mut cursor = indices.walk();
    let ids: Vec<Node> = indices
        .named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect();
    if ids.len() != 1 || ids[0].kind() != "identifier" {
        return None;
    }
    Some((
        text(argument, source).to_string(),
        text(ids[0], source).to_string(),
    ))
}

fn subscript_is_direct_read(subscript: Node) -> bool {
    let Some(parent) = subscript.parent() else {
        return false;
    };
    match parent.kind() {
        "assignment_expression" => parent
            .child_by_field_name("left")
            .map(|n| n.id() != subscript.id())
            .unwrap_or(false),
        "binary_expression" => true,
        "condition_clause" => true,
        "parenthesized_expression" => true,
        _ => false,
    }
}

fn choose_binding_name(function: Node, source: &[u8]) -> Option<&'static str> {
    let mut used = HashSet::new();
    for_each(function, &mut |n| {
        if matches!(n.kind(), "identifier" | "type_identifier") {
            used.insert(text(n, source).to_string());
        }
    });
    ["item", "element", "elem", "value", "current"]
        .into_iter()
        .find(|candidate| !used.contains(*candidate))
}

fn single_named_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let mut children = node.named_children(&mut cursor);
    let first = children.next()?;
    if children.next().is_some() {
        return None;
    }
    Some(first)
}

/// Accept `v.size()` directly, or with a harmless numeric cast around it:
/// `static_cast<int>(v.size())`, `(int)v.size()`, `int(v.size())`.
/// The returned string is the container identifier.
fn container_from_size_condition(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "parenthesized_expression" => {
            container_from_size_condition(single_named_child(node)?, bytes)
        }
        "cast_expression" => {
            container_from_size_condition(node.child_by_field_name("value")?, bytes)
        }
        "call_expression" => {
            let function = node.child_by_field_name("function")?;
            if function.kind() == "field_expression" {
                let field = function.child_by_field_name("field")?;
                if text(field, bytes) != "size" {
                    return None;
                }
                let arguments = node.child_by_field_name("arguments")?;
                let mut cursor = arguments.walk();
                if arguments.named_children(&mut cursor).next().is_some() {
                    return None;
                }
                let container = function.child_by_field_name("argument")?;
                if container.kind() != "identifier" {
                    return None;
                }
                Some(text(container, bytes).to_string())
            } else if function.kind() == "template_function" {
                let name = function.child_by_field_name("name")?;
                if text(name, bytes) != "static_cast" {
                    return None;
                }
                let arguments = node.child_by_field_name("arguments")?;
                container_from_size_condition(single_named_child(arguments)?, bytes)
            } else if function.kind() == "primitive_type" {
                let arguments = node.child_by_field_name("arguments")?;
                container_from_size_condition(single_named_child(arguments)?, bytes)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn suggest_range_for(for_node: Node, ctx: &mut Context) {
    if has_unsafe_nodes(for_node) {
        return;
    }
    let Some(initializer) = for_node.child_by_field_name("initializer") else {
        return;
    };
    if initializer.kind() != "declaration" {
        return;
    }
    let Some(init_declarator) = initializer.child_by_field_name("declarator") else {
        return;
    };
    if init_declarator.kind() != "init_declarator" {
        return;
    }
    let Some(index_var) = init_declarator.child_by_field_name("declarator") else {
        return;
    };
    if index_var.kind() != "identifier" || text(index_var, ctx.bytes) != "i" {
        return;
    }
    let Some(initial_value) = init_declarator.child_by_field_name("value") else {
        return;
    };
    if text(initial_value, ctx.bytes).trim() != "0" {
        return;
    }
    let Some(update) = for_node.child_by_field_name("update") else {
        return;
    };
    if update.kind() != "update_expression" {
        return;
    }
    if !matches!(text(update, ctx.bytes).trim(), "++i" | "i++") {
        return;
    }
    let Some(condition) = for_node.child_by_field_name("condition") else {
        return;
    };
    if condition.kind() != "binary_expression" {
        return;
    }
    let op = condition
        .child_by_field_name("operator")
        .map(|n| text(n, ctx.bytes))
        .unwrap_or("");
    if op != "<" && op != "!=" {
        return;
    }
    let Some(left) = condition.child_by_field_name("left") else {
        return;
    };
    let Some(right) = condition.child_by_field_name("right") else {
        return;
    };
    if left.kind() != "identifier" || text(left, ctx.bytes) != "i" {
        return;
    }
    let Some(container) = container_from_size_condition(right, ctx.bytes) else {
        return;
    };
    let Some(body) = for_node.child_by_field_name("body") else {
        return;
    };

    let mut subscripts = Vec::new();
    let mut allowed_subscript_ids = HashSet::new();
    let mut safe_reads = true;
    let mut uses_container_only_in_subscripts = true;
    let mut uses_index_only_in_subscripts = true;
    for_each(body, &mut |n| {
        if n.kind() == "subscript_expression" {
            if let Some((arg, idx)) = subscript_direct_info(n, ctx.bytes) {
                if arg == container && idx == "i" {
                    subscripts.push(n);
                    allowed_subscript_ids.insert(n.id());
                    if !subscript_is_direct_read(n) {
                        safe_reads = false;
                    }
                }
            }
        }
        if matches!(n.kind(), "identifier" | "type_identifier") {
            let value = text(n, ctx.bytes);
            if value == container {
                let direct_subscript_arg = n
                    .parent()
                    .map(|p| {
                        p.kind() == "subscript_expression"
                            && allowed_subscript_ids.contains(&p.id())
                            && p.child_by_field_name("argument")
                                .map(|a| a.id() == n.id())
                                .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !direct_subscript_arg {
                    uses_container_only_in_subscripts = false;
                }
            }
            if value == "i" {
                let in_allowed_index = n
                    .parent()
                    .and_then(|p| {
                        if p.kind() == "subscript_argument_list" {
                            p.parent()
                        } else {
                            Some(p)
                        }
                    })
                    .map(|p| {
                        p.kind() == "subscript_expression"
                            && allowed_subscript_ids.contains(&p.id())
                    })
                    .unwrap_or(false);
                if !in_allowed_index {
                    uses_index_only_in_subscripts = false;
                }
            }
        }
    });
    if subscripts.is_empty() || !uses_container_only_in_subscripts || !uses_index_only_in_subscripts
    {
        return;
    }
    let function = (|| {
        let mut current = for_node.parent();
        while let Some(node) = current {
            if node.kind() == "function_definition" {
                return Some(node);
            }
            current = node.parent();
        }
        None
    })();
    let Some(function) = function else {
        return;
    };
    let Some(binding) = choose_binding_name(function, ctx.bytes) else {
        return;
    };
    let known_type = container_declaration_in_function(function, ctx.bytes, &container)
        .map(|t| known_sequence_container_type(&t))
        .unwrap_or(false);
    let auto_applicable = known_type && safe_reads;
    let binding_text = if auto_applicable {
        format!("const auto& {binding}")
    } else if safe_reads {
        format!("const auto& {binding}")
    } else {
        format!("auto&& {binding}")
    };
    let header_prefix = &ctx.source[for_node.start_byte()..body.start_byte()];
    let Some(close_paren) = header_prefix.rfind(')') else {
        return;
    };
    let header_tail = &header_prefix[close_paren + 1..];
    let new_header = format!("for ({binding_text} : {container})");

    let body_start = body.start_byte();
    let mut body_text = text(body, ctx.bytes).to_string();
    let mut ranges: Vec<(usize, usize)> = subscripts
        .iter()
        .map(|s| (s.start_byte() - body_start, s.end_byte() - body_start))
        .collect();
    ranges.sort_by(|a, b| b.0.cmp(&a.0));
    for (start, end) in ranges {
        if end <= body_text.len() {
            body_text.replace_range(start..end, binding);
        }
    }
    let replacement = format!("{new_header}{header_tail}{body_text}");
    let explanation = if auto_applicable {
        "索引只用于读取该容器的元素，改为范围 for 后不再需要维护下标、比较 size() 和写 v[i]，少一层认知负担，也不会出现下标写错的问题。"
    } else if !safe_reads {
        "索引只用于访问该容器，但循环体可能通过引用修改元素。范围 for 通常更清晰；请根据容器类型确认元素绑定（只读用 const auto&，修改用 auto&&）不会改变语义。"
    } else {
        "索引只用于读取该容器。范围 for 通常更清晰；无法从当前文件确认容器类型是否支持 begin/end，应用前请核对。"
    };
    ctx.add(
        "S2",
        "索引循环改为范围 for",
        format!(
            "`{container}[i]` 只按顺序遍历容器，可改为 `{new_header}`。{}",
            if auto_applicable {
                "可直接应用。"
            } else {
                "请人工确认容器类型与元素绑定。"
            }
        ),
        explanation,
        WarningCategory::Simplify,
        (for_node.start_byte(), for_node.end_byte()),
        Some((for_node.start_byte(), for_node.end_byte(), replacement)),
        auto_applicable,
    );
}

fn suggest_else_after_return(if_node: Node, ctx: &mut Context) {
    let Some(alternative) = if_node.child_by_field_name("alternative") else {
        return;
    };
    if has_unsafe_nodes(if_node) {
        return;
    }
    let Some(consequence) = if_node.child_by_field_name("consequence") else {
        return;
    };
    if !branch_always_exits(consequence) {
        return;
    }
    let alternative_branch = else_branch(alternative);
    // S1 already covers the compact boolean-return case.
    if let Some(branch) = alternative_branch {
        if single_statement_bool_return(consequence).is_some()
            && single_statement_bool_return(branch).is_some()
        {
            return;
        }
    }
    ctx.add(
        "S4",
        "去掉 return 后面的 else",
        "then 分支已经以 return/throw 结束，后面的 else 可以去掉并减少一级缩进。",
        "去掉多余的 else 后，控制流从缩进上就能看出：失败路径已经提前返回，后续代码只处理 else 的情况。应用时请手动调整大括号和缩进。",
        WarningCategory::Simplify,
        (if_node.start_byte(), if_node.end_byte()),
        None,
        false,
    );
}

fn suggest_nested_if(if_node: Node, ctx: &mut Context) {
    if if_node.child_by_field_name("alternative").is_some()
        || has_unsafe_nodes(if_node)
        || !condition_is_simple(if_node, ctx.bytes)
    {
        return;
    }
    let Some(outer_condition) = condition_value(if_node) else {
        return;
    };
    let Some(consequence) = if_node.child_by_field_name("consequence") else {
        return;
    };
    if consequence.kind() != "compound_statement" {
        return;
    }
    let mut cursor = consequence.walk();
    let statements: Vec<Node> = consequence
        .named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect();
    if statements.len() != 1 {
        return;
    }
    let inner = statements[0];
    if inner.kind() != "if_statement"
        || inner.child_by_field_name("alternative").is_some()
        || !condition_is_simple(inner, ctx.bytes)
    {
        return;
    }
    let Some(inner_condition) = condition_value(inner) else {
        return;
    };
    let Some(inner_consequence) = inner.child_by_field_name("consequence") else {
        return;
    };
    let outer_cond = text(outer_condition, ctx.bytes).trim();
    let inner_cond = text(inner_condition, ctx.bytes).trim();
    if outer_cond.is_empty() || inner_cond.is_empty() {
        return;
    }
    let replacement = format!(
        "if (({outer_cond}) && ({inner_cond})) {}",
        text(inner_consequence, ctx.bytes)
    );
    ctx.add(
        "S5",
        "合并嵌套 if",
        "外层 if 只包了一个内层 if，可以合并为一次短路条件判断。",
        "`a && b` 保持先判断 a、a 为真才判断 b 的短路顺序，减少一层大括号和缩进。条件已加括号，避免逗号等低优先级表达式改变含义。",
        WarningCategory::Simplify,
        (if_node.start_byte(), if_node.end_byte()),
        Some((if_node.start_byte(), if_node.end_byte(), replacement)),
        true,
    );
}

fn suggest_endl(root: Node, ctx: &mut Context) {
    for_each(root, &mut |n| {
        if n.kind() == "qualified_identifier" && text(n, ctx.bytes).trim() == "std::endl" {
            ctx.add(
                "S3",
                "避免不必要的 std::endl",
                "如果不需要立即刷新，`std::endl` 可改为 `'\\n'`。",
                "`std::endl` 会输出换行并强制刷新缓冲区；`'\\n'` 只输出换行，通常更快。若程序需要立刻看到输出（例如交互或崩溃前日志），请保留 std::endl。",
                WarningCategory::Simplify,
                (n.start_byte(), n.end_byte()),
                Some((n.start_byte(), n.end_byte(), "'\\n'".to_string())),
                false,
            );
        }
    });
}

fn suggest_using_namespace(root: Node, ctx: &mut Context) {
    let std_names = std_candidates(root, ctx.bytes);
    for_each(root, &mut |n| {
        if n.kind() != "using_declaration" {
            return;
        }
        let raw = text(n, ctx.bytes);
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if compact != "usingnamespacestd;" {
            return;
        }
        let example = if std_names.is_empty() {
            "using std::vector; using std::cout;".to_string()
        } else {
            std_names
                .iter()
                .take(5)
                .map(|name| format!("using std::{name};"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        ctx.add(
            "N1",
            "不要整个引入 std 命名空间",
            format!("把 `using namespace std;` 改为按需的 `using std::xxx;` 或 `std::xxx`，例如：{example}"),
            "`using namespace std;` 会把整个标准库命名空间拉进当前作用域，容易和用户类型/函数发生名字冲突，也可能改变重载决议。只引入实际使用的名字更安全，也让依赖关系可见。列出的名字来自当前文件，需人工核对；本建议不自动改写。",
            WarningCategory::Safety,
            (n.start_byte(), n.end_byte()),
            None,
            false,
        );
    });
}

fn suggest_macros(root: Node, ctx: &mut Context) {
    let header = is_header_file(ctx.file_path);
    let mut macros = Vec::new();
    for_each(root, &mut |n| {
        if n.kind() == "preproc_def" || n.kind() == "preproc_function_def" {
            macros.push(n);
        }
    });
    for macro_node in macros {
        if has_unsafe_macro_descendants(macro_node) || is_under_conditional_preproc(macro_node) {
            continue;
        }
        let Some(name_node) = macro_node.child_by_field_name("name") else {
            continue;
        };
        let name = text(name_node, ctx.bytes).to_string();
        if name.is_empty() || in_conditional_line(ctx.source, &name) {
            continue;
        }
        let Some(value_node) = macro_node.child_by_field_name("value") else {
            continue;
        };
        let value = text(value_node, ctx.bytes).trim();
        if value.is_empty()
            || value.contains("##")
            || value.contains('\\')
            || value.contains("//")
            || value.contains("/*")
        {
            continue;
        }
        let uses = identifier_uses(
            root,
            ctx.bytes,
            &name,
            name_node.start_byte(),
            name_node.end_byte(),
        );
        if uses == 0 {
            continue;
        }
        let (highlight_start, highlight_end) = {
            let (start, end) = bytes_trimmed(macro_node, ctx.bytes);
            (start, end)
        };
        let trailing_newline = ctx.source
            [macro_node.end_byte().saturating_sub(1)..macro_node.end_byte()]
            .starts_with('\n');
        let cross_file_note = if header {
            "这是头文件中的宏，可能被其他翻译单元使用；请搜索整个项目后再修改，本建议不会自动应用。"
        } else {
            "这是当前源文件中的宏，请确认没有其他文件包含它；本建议不会自动应用。"
        };
        if macro_node.kind() == "preproc_def" {
            if is_type_alias_fragment(value) {
                let new_text = format!("using {name} = {value};");
                let edit_text = if trailing_newline {
                    format!("{new_text}\n")
                } else {
                    new_text.clone()
                };
                ctx.add(
                    "M1",
                    "类型宏改为 using 别名",
                    format!("`#define {name} {value}` → `{new_text}`。"),
                    format!("简单类型宏没有类型检查、调试信息和作用域；`using` 别名能参与模板和重载，也更符合现代 C++。{cross_file_note}"),
                    WarningCategory::Macro,
                    (highlight_start, highlight_end),
                    Some((macro_node.start_byte(), macro_node.end_byte(), edit_text)),
                    false,
                );
                continue;
            }
            if is_constant_fragment(value) == Some(true) {
                let new_text = format!("inline constexpr auto {name} = {value};");
                let edit_text = if trailing_newline {
                    format!("{new_text}\n")
                } else {
                    new_text.clone()
                };
                ctx.add(
                    "M3",
                    "常量宏改为 constexpr",
                    format!("`#define {name} {value}` → `{new_text}`。"),
                    format!("字面量常量宏没有类型信息，也不参与作用域和重载；`inline constexpr` 常量保留编译期常量表达能力，编译器和调试器也能看到类型。{cross_file_note}"),
                    WarningCategory::Macro,
                    (highlight_start, highlight_end),
                    Some((macro_node.start_byte(), macro_node.end_byte(), edit_text)),
                    false,
                );
                continue;
            }
            continue;
        }

        // Function-like macro.
        let parent_kinds = ancestor_kinds(macro_node);
        if parent_kinds.iter().any(|k| {
            *k == "function_definition"
                || *k == "compound_statement"
                || *k == "class_specifier"
                || *k == "struct_specifier"
        }) {
            continue;
        }
        let Some(params_node) = macro_node.child_by_field_name("parameters") else {
            continue;
        };
        let params_text = text(params_node, ctx.bytes);
        if params_text.contains("...") {
            continue;
        }
        let mut params = Vec::new();
        let mut cursor = params_node.walk();
        for child in params_node.named_children(&mut cursor) {
            if child.kind() == "identifier" {
                params.push(text(child, ctx.bytes).to_string());
            }
        }
        if params.is_empty() || params.len() > 6 {
            continue;
        }
        let mut parser = new_parser();
        if !function_like_expression_is_safe(&mut parser, value, &params) {
            continue;
        }
        let type_params: Vec<String> = (1..=params.len()).map(|i| format!("T{i}")).collect();
        let template_params = type_params
            .iter()
            .map(|p| format!("class {p}"))
            .collect::<Vec<_>>()
            .join(", ");
        let template = format!("template<{template_params}>");
        let signature = params
            .iter()
            .enumerate()
            .map(|(i, p)| format!("{} {p}", type_params[i]))
            .collect::<Vec<_>>()
            .join(", ");
        let new_text =
            format!("{template}\ninline auto {name}({signature}) {{\n    return ({value});\n}}");
        let edit_text = if trailing_newline {
            format!("{new_text}\n")
        } else {
            new_text.clone()
        };
        ctx.add(
            "M2",
            "函数式宏改为 inline 函数",
            format!("`#define {name}({}) {value}` 可考虑展开为模板 inline 函数。", params.join(", ")),
            format!("函数式宏在调用处文本替换，不参与类型检查、重载和调试；简单表达式宏可以改成模板 inline 函数。注意：宏参数可能被多次求值，且宏依赖调用处名字查找/重载；函数化后这些语义可能变化，必须人工核对。{cross_file_note}"),
            WarningCategory::Macro,
            (highlight_start, highlight_end),
            Some((macro_node.start_byte(), macro_node.end_byte(), edit_text)),
            false,
        );
    }
}

fn suggest_bitwise_readability(root: Node, ctx: &mut Context) {
    for_each(root, &mut |n| {
        if n.kind() != "binary_expression" {
            return;
        }
        let Some(operator) = n.child_by_field_name("operator") else {
            return;
        };
        if text(operator, ctx.bytes) != "&" {
            return;
        }
        let Some(left) = n.child_by_field_name("left") else {
            return;
        };
        let Some(mut right) = n.child_by_field_name("right") else {
            return;
        };
        // Accept `x & 1`, `x & 0x1`, `x & 1u` and harmless extra parentheses.
        while right.kind() == "parenthesized_expression" {
            let mut cursor = right.walk();
            let children: Vec<_> = right.named_children(&mut cursor).collect();
            if children.len() != 1 {
                break;
            }
            right = children[0];
        }
        if right.kind() != "number_literal" {
            return;
        }
        let right_text = text(right, ctx.bytes).trim();
        if parse_integer_literal(right_text) != Some(1) {
            return;
        }
        let left_text = text(left, ctx.bytes).trim();
        ctx.add(
            "R1",
            "`& 1` 可读性提示",
            format!(
                "这里用 `{left_text} & {right_text}` 判断奇偶时，建议写成 `{left_text} % 2`，可读性更好。"
            ),
            format!(
                "现代编译器通常会把 `% 2` 优化成与 `& 1` 等价的指令，手动位运算不一定更快，但会降低可读性，也容易让人误以为这里在处理位标志。注意负数语义不同：例如 `-3 & 1` 是 1，而 `-3 % 2` 是 -1；确认 `{left_text}` 非负或本来就在判断奇偶后再替换。若这里是明确的位标志检查，请保留 `& 1` 并加注释。本规则只提示，不会自动修改。"
            ),
            WarningCategory::Simplify,
            (n.start_byte(), n.end_byte()),
            Some((n.start_byte(), n.end_byte(), format!("({left_text} % 2)"))),
            false,
        );
    });
}

/// Analyze one C++ source document. The analyzer is intentionally conservative: it never
/// analyzes a tree with syntax errors and only auto-applies rules with a small, auditable proof.
pub fn analyze_source(
    file_path: Option<&str>,
    source_text: &str,
    doc_version: u32,
) -> AnalysisResult {
    if source_text.len() > MAX_ANALYZED_BYTES {
        return AnalysisResult {
            suggestions: Vec::new(),
            parse_error: false,
            too_large: true,
        };
    }
    let mut parser = new_parser();
    let Some(tree) = parse(&mut parser, source_text) else {
        return AnalysisResult {
            suggestions: Vec::new(),
            parse_error: true,
            too_large: false,
        };
    };
    let root = tree.root_node();
    if root.has_error() {
        return AnalysisResult {
            suggestions: Vec::new(),
            parse_error: true,
            too_large: false,
        };
    }
    let mut ctx = Context {
        source: source_text,
        bytes: source_text.as_bytes(),
        index: LineIndex::new(source_text),
        version: doc_version,
        file_path,
        suggestions: Vec::new(),
    };

    let mut if_nodes = Vec::new();
    let mut for_nodes = Vec::new();
    for_each(root, &mut |n| match n.kind() {
        "if_statement" => if_nodes.push(n),
        "for_statement" => for_nodes.push(n),
        _ => {}
    });
    for node in if_nodes {
        suggest_bool_returns(node, &mut ctx);
        suggest_else_after_return(node, &mut ctx);
        suggest_nested_if(node, &mut ctx);
    }
    for node in for_nodes {
        suggest_range_for(node, &mut ctx);
    }
    suggest_endl(root, &mut ctx);
    suggest_using_namespace(root, &mut ctx);
    suggest_macros(root, &mut ctx);
    suggest_bitwise_readability(root, &mut ctx);

    ctx.suggestions.sort_by(|a, b| {
        (a.range.start.line, a.range.start.character, &a.rule_id).cmp(&(
            b.range.start.line,
            b.range.start.character,
            &b.rule_id,
        ))
    });
    AnalysisResult {
        suggestions: ctx.suggestions,
        parse_error: false,
        too_large: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(src: &str) -> Vec<String> {
        analyze_source(Some("test.cpp"), src, 1)
            .suggestions
            .into_iter()
            .map(|s| s.rule_id)
            .collect()
    }

    fn suggestion(src: &str, rule: &str) -> Option<SuggestionDto> {
        analyze_source(Some("test.cpp"), src, 1)
            .suggestions
            .into_iter()
            .find(|s| s.rule_id == rule)
    }

    #[test]
    fn s1_boolean_return() {
        let src = "int f(int a) {\n    if (a > 0) return true; else return false;\n}\n";
        let s = suggestion(src, "S1").expect("S1");
        assert!(s.auto_applicable);
        assert_eq!(s.edit.unwrap().new_text, "return static_cast<bool>(a > 0);");
    }

    #[test]
    fn s2_index_loop_to_range_for() {
        let src = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int sum = 0;\n    for (int i = 0; i < v.size(); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        let s = suggestion(src, "S2").expect("S2");
        assert!(s.auto_applicable, "{}", s.explanation);
        let edit = s.edit.unwrap();
        assert!(
            edit.new_text.contains("for (const auto& item : v)"),
            "{}",
            edit.new_text
        );
        assert!(edit.new_text.contains("sum += item;"), "{}", edit.new_text);
        assert!(!edit.new_text.contains("v[i]"), "{}", edit.new_text);
    }

    #[test]
    fn s2_does_not_fire_when_index_escapes() {
        let src = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int sum = 0;\n    for (int i = 0; i < v.size(); ++i) {\n        sum += v[i] + i;\n    }\n    return sum;\n}\n";
        assert!(suggestion(src, "S2").is_none());
    }

    #[test]
    fn s2_accepts_cast_wrapped_size() {
        let direct = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int sum = 0;\n    for (int i = 0; i < static_cast<int>(v.size()); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        let s = suggestion(direct, "S2").expect("static_cast S2");
        assert!(s
            .edit
            .as_ref()
            .unwrap()
            .new_text
            .contains("for (const auto& item : v)"));
        assert!(s.auto_applicable);
        let c_cast = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int sum = 0;\n    for (int i = 0; i < (int)v.size(); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        assert!(suggestion(c_cast, "S2").is_some());
        let bad_cast = "#include <vector>\nint main() {\n    std::vector<int> v;\n    int sum = 0;\n    for (int i = 0; i < static_cast<int>(v.size() + 1); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        assert!(suggestion(bad_cast, "S2").is_none());

        let initialized = "#include <vector>\nint main() {\n    std::vector<int> v = {1, 2, 3};\n    int sum = 0;\n    for (int i = 0; i < static_cast<int>(v.size()); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        let s = suggestion(initialized, "S2").expect("initialized container S2");
        assert!(s.auto_applicable, "{}", s.explanation);

        let using_std = "using namespace std;\n#include <vector>\nint main() {\n    vector<int> v = {1, 2, 3};\n    int sum = 0;\n    for (int i = 0; i < v.size(); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        let s = suggestion(using_std, "S2").expect("using namespace container S2");
        assert!(s.auto_applicable, "{}", s.explanation);

        let custom = "#include <vector>\nstruct Bag { int size() const; };\nint main() {\n    Bag v = {};\n    int sum = 0;\n    for (int i = 0; i < v.size(); ++i) {\n        sum += v[i];\n    }\n    return sum;\n}\n";
        let s = suggestion(custom, "S2").expect("unknown container S2 is still shown as advisory");
        assert!(!s.auto_applicable);
    }

    #[test]
    fn s4_else_after_return() {
        let src = "int f(int a) {\n    if (a) { return 1; } else { a = 2; }\n    return a;\n}\n";
        assert!(rules(src).contains(&"S4".to_string()));
    }

    #[test]
    fn s5_nested_if() {
        let src = "int f(int a, int b) {\n    if (a > 0) { if (b > 0) { return 1; } }\n    return 0;\n}\n";
        let s = suggestion(src, "S5").expect("S5");
        assert!(s.edit.unwrap().new_text.contains("if ((a > 0) && (b > 0))"));
    }

    #[test]
    fn s3_endl_advice() {
        let src = "#include <iostream>\nint main() { std::cout << std::endl; }\n";
        let s = suggestion(src, "S3").expect("S3");
        assert!(!s.auto_applicable);
        assert!(s.edit.unwrap().new_text.contains("'\\n'"));
    }

    #[test]
    fn n1_using_namespace_std() {
        let src = "#include <vector>\nusing namespace std;\nint main(){ vector<int> v; }\n";
        let s = suggestion(src, "N1").expect("N1");
        assert_eq!(s.category, WarningCategory::Safety);
        assert!(s.message.contains("using std::"));
    }

    #[test]
    fn macros_are_modernized_conservatively() {
        let src = "#define ll long long\n#define ADD(a, b) ((a) + (b))\n#define MAXN 100005\nint main(){ ll x = ADD(1, 2); return MAXN + x; }\n";
        let result = analyze_source(Some("test.cpp"), src, 1);
        assert!(!result.parse_error);
        let m1 = result
            .suggestions
            .iter()
            .find(|s| s.rule_id == "M1")
            .expect("M1");
        assert_eq!(
            m1.edit.as_ref().unwrap().new_text.trim(),
            "using ll = long long;"
        );
        assert!(!m1.auto_applicable);
        let m2 = result
            .suggestions
            .iter()
            .find(|s| s.rule_id == "M2")
            .expect("M2");
        assert!(m2
            .edit
            .as_ref()
            .unwrap()
            .new_text
            .contains("template<class T1, class T2>"));
        let m3 = result
            .suggestions
            .iter()
            .find(|s| s.rule_id == "M3")
            .expect("M3");
        assert_eq!(
            m3.edit.as_ref().unwrap().new_text.trim(),
            "inline constexpr auto MAXN = 100005;"
        );
    }

    #[test]
    fn bitwise_and_one_is_a_readability_hint_only() {
        // Include guards and plain `%` arithmetic must not trigger the hint.
        let guard_src =
            "#ifndef CPPEDITOR_H\n#define CPPEDITOR_H\nint f(int x) { return x % 2; }\n#endif\n";
        let guarded = analyze_source(Some("test.hpp"), guard_src, 1);
        assert!(!guarded
            .suggestions
            .iter()
            .any(|s| s.rule_id.starts_with('M')));
        assert!(!guarded.suggestions.iter().any(|s| s.rule_id == "R1"));
        for src in [
            "int f(int x) { return x % 2; }\n",
            "int f(int x) { return x % 4; }\n",
        ] {
            let result = analyze_source(Some("test.cpp"), src, 1);
            assert!(!result.suggestions.iter().any(|s| s.rule_id == "R1"));
            // The old performance hint must not suggest rewriting `%` into bit tricks.
            assert!(!result
                .suggestions
                .iter()
                .any(|s| matches!(s.rule_id.as_str(), "P1" | "P2")));
        }

        for src in [
            "int f(int x) { return x & 1; }\n",
            "int f(int x) { return x & 0x1u; }\n",
            "int f(int x) { return x & (1); }\n",
            "int f(int x) { return (x & 1) == 0; }\n",
        ] {
            let result = analyze_source(Some("test.cpp"), src, 1);
            let r1 = result
                .suggestions
                .iter()
                .find(|s| s.rule_id == "R1")
                .unwrap_or_else(|| panic!("missing R1 for {src}"));
            assert!(r1.message.contains("可读性"));
            assert!(r1.message.contains("x % 2"));
            assert!(r1.explanation.contains("负数"));
            assert!(r1.explanation.contains("不会自动修改"));
            assert_eq!(r1.category, WarningCategory::Simplify);
            assert_eq!(r1.edit.as_ref().expect("edit").new_text, "(x % 2)");
            assert!(!r1.auto_applicable);
        }
    }

    #[test]
    fn parse_errors_suppress_local_rules() {
        let src = "int main( {";
        let result = analyze_source(Some("test.cpp"), src, 1);
        assert!(result.parse_error);
        assert!(result.suggestions.is_empty());
    }
}
