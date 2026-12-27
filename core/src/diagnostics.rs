use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::model::{Diagnostic, Severity, TextPosition, TextRange};
use crate::util::{strip_ansi, LineIndex};
use crate::warnings::{classify_warning, normalize_code};

/// Read a UTF-8 file and build a line index for compiler column conversion.
pub fn line_index_for_path(path: &Path) -> Option<LineIndex> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(LineIndex::new(&text))
}

static DIAGNOSTIC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<file>.+?):(?P<line>\d+):(?:(?P<col>\d+):)?\s*(?P<sev>fatal error|error|warning|note):\s*(?P<msg>.*)$",
    )
    .expect("valid diagnostic regex")
});
static CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*\[(?P<code>-W[^\]]+)\]\s*$").expect("valid warning code regex")
});

pub fn parse_compiler_diagnostics(
    output: &str,
    working_dir: &Path,
    version: Option<i64>,
) -> Vec<Diagnostic> {
    let clean = strip_ansi(output);
    let mut result = Vec::new();
    let mut cache: HashMap<PathBuf, Option<LineIndex>> = HashMap::new();

    for raw_line in clean.lines() {
        let Some(caps) = DIAGNOSTIC_RE.captures(raw_line) else {
            continue;
        };
        let file_raw = caps.name("file").map(|m| m.as_str()).unwrap_or("");
        if file_raw.is_empty() || file_raw.starts_with("<") || file_raw == "collect2" {
            continue;
        }
        let line_no: u32 = caps
            .name("line")
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let col_no: u32 = caps
            .name("col")
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        if line_no == 0 {
            continue;
        }
        let sev_raw = caps.name("sev").map(|m| m.as_str()).unwrap_or("error");
        let severity = match sev_raw {
            "warning" => Severity::Warning,
            "note" => Severity::Info,
            _ => Severity::Error,
        };
        let mut message = caps
            .name("msg")
            .map(|m| m.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let code = CODE_RE
            .captures(&message)
            .and_then(|c| c.name("code").map(|m| normalize_code(m.as_str())));
        if let Some(m) = CODE_RE.find(&message) {
            message.truncate(m.start());
            message = message.trim_end().to_string();
        }
        let file_path = resolve_diag_path(file_raw, working_dir);
        let line_index = cache
            .entry(file_path.clone())
            .or_insert_with(|| line_index_for_path(&file_path));
        let (start_char, end_char) = match line_index {
            Some(index) if col_no > 0 => {
                let col = index.compiler_byte_column(line_no.saturating_sub(1), col_no);
                (col, col.saturating_add(1))
            }
            _ => {
                let col = col_no.saturating_sub(1);
                (col, col.saturating_add(1))
            }
        };
        let (category, explanation) = if matches!(severity, Severity::Warning) {
            let (cat, explanation) = classify_warning(code.as_deref(), &message);
            (Some(cat.as_str().to_string()), explanation)
        } else {
            (None, None)
        };
        result.push(Diagnostic {
            file: file_path.to_string_lossy().to_string(),
            range: TextRange {
                start: TextPosition {
                    line: line_no - 1,
                    character: start_char,
                },
                end: TextPosition {
                    line: line_no - 1,
                    character: end_char,
                },
            },
            severity,
            source: "compiler".to_string(),
            code,
            message,
            category,
            explanation,
            version,
        });
    }
    result
}

fn resolve_diag_path(file: &str, working_dir: &Path) -> PathBuf {
    let path = Path::new(file);
    let windows_absolute = file.len() >= 3
        && file.as_bytes()[1] == b':'
        && matches!(file.as_bytes()[2], b'\\' | b'/')
        && file.as_bytes()[0].is_ascii_alphabetic();
    if path.is_absolute() || windows_absolute {
        path.to_path_buf()
    } else {
        working_dir.join(path)
    }
}

pub fn diagnostic_at_line(
    file: &str,
    line: u32,
    message: &str,
    severity: Severity,
    code: Option<&str>,
    version: Option<i64>,
) -> Diagnostic {
    Diagnostic {
        file: file.to_string(),
        range: TextRange {
            start: TextPosition { line, character: 0 },
            end: TextPosition { line, character: 0 },
        },
        severity,
        source: "compiler".to_string(),
        code: code.map(normalize_code),
        message: message.to_string(),
        category: None,
        explanation: None,
        version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gcc_and_clang_diagnostics() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("main.cpp");
        std::fs::write(&src, "int main() {\n    int x;\n    std::cout << y;\n}\n").unwrap();
        let output = "\x1b[01m\x1b[Kmain.cpp:3:18:\x1b[m\x1b[K \x1b[01;31m\x1b[Kerror: \x1b[m\x1b[K‘y’ was not declared in this scope\nmain.cpp:2:9: warning: unused variable ‘x’ [-Wunused-variable]\nmain.cpp:4:1: note: suggested alternative\n";
        let diags = parse_compiler_diagnostics(output, tmp.path(), None);
        assert_eq!(diags.len(), 3);
        let error = &diags[0];
        assert_eq!(error.severity, Severity::Error);
        assert_eq!(error.range.start.line, 2);
        assert_eq!(error.range.start.character, 17);
        let warning = &diags[1];
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(warning.code.as_deref(), Some("unused-variable"));
        assert_eq!(warning.category.as_deref(), Some("simplify"));
        assert_eq!(warning.explanation.as_ref().unwrap().contains("变量"), true);
        assert_eq!(diags[2].severity, Severity::Info);
    }

    #[test]
    fn parses_windows_style_paths_without_file_access() {
        let diags = parse_compiler_diagnostics(
            "C:\\Users\\a b\\main.cpp:7:2: error: 'x' was not declared\n",
            Path::new("C:\\Users\\a b"),
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].file, "C:\\Users\\a b\\main.cpp");
        assert_eq!(diags[0].range.start.line, 6);
    }
}
