use crate::model::WarningCategory;

/// Normalize a compiler/LSP warning code into a bare, lowercase identifier.
pub fn normalize_code(code: &str) -> String {
    let trimmed = code.trim().trim_start_matches('[').trim_end_matches(']');
    let mut value = trimmed.to_ascii_lowercase();
    for prefix in ["clang-diagnostic-", "-w", "clang-"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest.to_string();
            break;
        }
    }
    value
}

fn category_for(code: &str) -> WarningCategory {
    const SIMPLIFY: &[&str] = &[
        "unused-variable",
        "unused-but-set-variable",
        "unused-function",
        "unused-parameter",
        "unused-value",
        "unused-local-typedef",
        "unused-private-field",
        "redundant-decls",
        "redundant-declaration",
        "unused-label",
        "unused-const-variable",
    ];
    const SAFETY: &[&str] = &[
        "shadow",
        "conversion",
        "sign-conversion",
        "sign-compare",
        "format",
        "format-security",
        "format-nonliteral",
        "uninitialized",
        "maybe-uninitialized",
        "conditionally-uninitialized",
        "return-type",
        "misleading-indentation",
        "dangling-reference",
        "dangling-else",
        "array-bounds",
        "stringop-overflow",
        "stringop-truncation",
        "stringop-overread",
        "null-dereference",
        "use-after-free",
        "use-after-move",
        "unsequenced",
        "int-in-bool-context",
        "bool-compare",
        "division-by-zero",
        "shift-count-overflow",
        "shift-negative-value",
        "delete-non-virtual-dtor",
        "non-virtual-dtor",
        "overloaded-virtual",
        "implicit-fallthrough",
        "missing-field-initializers",
        "parentheses",
        "switch",
        "strict-aliasing",
        "strict-overflow",
        "sequence-point",
        "vla",
        "narrowing",
        "narrowing-conversions",
    ];
    const PERFORMANCE: &[&str] = &[
        "pessimizing-move",
        "redundant-move",
        "performance-unnecessary-value-param",
        "performance-unnecessary-copy-initialization",
        "performance-for-range-copy",
        "performance-move-const-arg",
    ];
    if SIMPLIFY.contains(&code) {
        WarningCategory::Simplify
    } else if SAFETY.contains(&code) {
        WarningCategory::Safety
    } else if PERFORMANCE.contains(&code) {
        WarningCategory::Performance
    } else {
        WarningCategory::Other
    }
}

fn explanation_for(code: &str, category: WarningCategory) -> Option<String> {
    let text = match code {
        "unused-variable" => "变量没有被使用。删除它可以让代码更短更清晰；如果只是为了调试暂时保留，可以使用 [[maybe_unused]]。",
        "unused-but-set-variable" => "变量被赋值但从未被读取。删除赋值和变量通常能直接让代码更简洁。",
        "unused-parameter" => "参数未被使用。若它属于接口约定，可以把参数写成未命名，或加 [[maybe_unused]] 表明这是有意的。",
        "unused-function" => "函数没有被使用。内部辅助函数可删除；公开 API 请确认是否由其他文件调用。",
        "unused-value" => "表达式的结果未被使用，这可能是一次无效计算或漏掉的赋值。",
        "redundant-decls" | "redundant-declaration" => "存在重复声明，保留一份即可减少冗余。",
        "shadow" => "内层变量遮蔽了外层的同名变量，容易读错或误用。请重命名其中一个局部变量。",
        "conversion" | "sign-conversion" | "narrowing" | "narrowing-conversions" => {
            "发生了隐式数值转换，可能丢失信息或改变符号。请改用一致的类型，或在确实需要时显式转换并检查范围。"
        }
        "sign-compare" => "有符号数与无符号数比较时，负数可能被转换成很大的无符号值。请统一类型或显式检查范围。",
        "format" | "format-security" | "format-nonliteral" => {
            "printf/scanf 风格的格式串与参数不匹配，可能造成未定义行为或安全问题。请让格式符与参数类型一一对应。"
        }
        "uninitialized" | "maybe-uninitialized" | "conditionally-uninitialized" => {
            "变量可能在使用前尚未初始化，这会读取不确定的值。请在声明时或所有读取路径之前初始化它。"
        }
        "return-type" => "部分控制流没有返回值，可能导致未定义行为。请确保所有路径都有返回值。",
        "misleading-indentation" => "缩进看起来像属于 if/else，但实际结构并非如此。请加花括号，让控制范围一目了然。",
        "dangling-reference" => "引用指向的对象可能已经结束生命周期。返回值或引用前请确认它仍然有效。",
        "array-bounds" | "stringop-overflow" | "stringop-truncation" | "stringop-overread" => {
            "数组或缓冲区的访问可能越界。先验证长度，再读写，避免内存破坏。"
        }
        "null-dereference" => "这里可能在空指针上解引用。请先检查指针是否为空。",
        "use-after-free" | "use-after-move" => "对象已经释放或被移动后仍被使用。请检查生命周期和所有权。",
        "delete-non-virtual-dtor" | "non-virtual-dtor" => {
            "通过基类指针删除派生类对象时，缺少虚析构函数可能导致未定义行为。请让基类析构函数为虚拟。"
        }
        "overloaded-virtual" => "派生类函数隐藏了基类的重载函数，请确认是否真的需要隐藏。",
        "implicit-fallthrough" => "switch 分支可能意外贯穿到下一个分支。若不是有意为之，请加 break；若是，请用 [[fallthrough]] 说明。",
        "pessimizing-move" | "redundant-move" => {
            "这里的 std::move 妨碍了编译器进行返回值优化，或重复移动。通常直接返回局部变量/参数更简单也更快。"
        }
        "performance-unnecessary-value-param" | "performance-for-range-copy" => {
            "这里存在不必要的拷贝，可考虑按 const 引用传递或引用遍历；只在确实需要副本时才拷贝。"
        }
        "performance-unnecessary-copy-initialization" => "这里初始化产生了不必要的拷贝，可改用引用或移动。",
        "performance-move-const-arg" => "对 const 对象使用 std::move 不会真正移动，反而可能带来额外拷贝。",
        _ => "",
    };
    if !text.is_empty() {
        return Some(text.to_string());
    }
    match category {
        WarningCategory::Simplify => {
            Some("这条警告提示可以删除或合并多余代码，使意图更直接。".into())
        }
        WarningCategory::Safety => {
            Some("这条警告涉及潜在的错误或安全风险，建议结合上下文检查。".into())
        }
        WarningCategory::Performance => {
            Some("这条警告涉及不必要的拷贝或优化机会；先确认性能收益再改写。".into())
        }
        _ => None,
    }
}

/// Classify a warning and provide a short Chinese explanation. Unknown codes are deliberately
/// placed in "其他" instead of being mislabeled as safety or simplification.
pub fn classify_warning(code: Option<&str>, _message: &str) -> (WarningCategory, Option<String>) {
    let normalized = code.map(normalize_code).unwrap_or_default();
    if normalized.is_empty() {
        return (WarningCategory::Other, None);
    }
    let category = category_for(&normalized);
    let explanation = explanation_for(&normalized, category);
    (category, explanation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_unused_and_shadow_warnings() {
        assert_eq!(
            classify_warning(Some("-Wunused-variable"), "").0,
            WarningCategory::Simplify
        );
        assert_eq!(
            classify_warning(Some("clang-diagnostic-shadow"), "").0,
            WarningCategory::Safety
        );
        assert_eq!(
            classify_warning(Some("pessimizing-move"), "").0,
            WarningCategory::Performance
        );
        assert_eq!(
            classify_warning(Some("brand-new-warning"), "").0,
            WarningCategory::Other
        );
        assert!(classify_warning(Some("unused-variable"), "")
            .1
            .unwrap()
            .contains("变量"));
    }

    #[test]
    fn normalizes_codes() {
        assert_eq!(
            normalize_code("clang-diagnostic-unused-variable"),
            "unused-variable"
        );
        assert_eq!(normalize_code("[-Wshadow]"), "shadow");
    }
}
