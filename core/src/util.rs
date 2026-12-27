use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::model::TextPosition;

pub static ANSI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").expect("valid ANSI regex"));

/// Strip ANSI escape sequences from compiler / tool output.
pub fn strip_ansi(input: &str) -> String {
    ANSI_RE.replace_all(input, "").into_owned()
}

/// Keeps byte offsets and both UTF-8 byte columns and UTF-16 columns derivable.
#[derive(Clone, Debug)]
pub struct LineIndex {
    text: String,
    line_starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0usize];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self {
            text: text.to_string(),
            line_starts,
        }
    }

    pub fn position(&self, byte_offset: usize) -> TextPosition {
        let byte_offset = byte_offset.min(self.text.len());
        let mut byte_offset = byte_offset;
        while byte_offset > 0 && !self.text.is_char_boundary(byte_offset) {
            byte_offset -= 1;
        }
        let line = match self.line_starts.binary_search(&byte_offset) {
            Ok(line) => line,
            Err(next) => next.saturating_sub(1),
        };
        let line_start = self.line_starts[line];
        let character = self.text[line_start..byte_offset].encode_utf16().count() as u32;
        TextPosition {
            line: line as u32,
            character,
        }
    }

    pub fn line_text(&self, line: u32) -> Option<&str> {
        let start = *self.line_starts.get(line as usize)?;
        let end = self
            .line_starts
            .get(line as usize + 1)
            .map(|v| v.saturating_sub(1))
            .unwrap_or(self.text.len());
        Some(self.text.get(start..end).unwrap_or(""))
    }

    /// Convert a 1-based byte column emitted by GCC/Clang into a 0-based UTF-16 column.
    pub fn compiler_byte_column(&self, line: u32, byte_column: u32) -> u32 {
        let Some(text) = self.line_text(line) else {
            return byte_column.saturating_sub(1);
        };
        let mut bounded = (byte_column.saturating_sub(1) as usize).min(text.len());
        while bounded > 0 && !text.is_char_boundary(bounded) {
            bounded -= 1;
        }
        text[..bounded].encode_utf16().count() as u32
    }
}

pub fn detect_eol(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else if text.contains('\r') {
        "\r"
    } else {
        "\n"
    }
}

pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn user_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(std::path::PathBuf::from))
}

pub fn file_mtime_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(duration.as_millis() as i64)
}

pub fn truncate_output(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… 输出已截断（共 {} 字节）", &text[..end], text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_columns_using_utf16() {
        let text = "int main() {\n    std::string s = \"你好\";\n}\n";
        let index = LineIndex::new(text);
        let byte = text.find('你').unwrap();
        let pos = index.position(byte);
        assert_eq!(pos.line, 1);
        assert_eq!(
            pos.character,
            "    std::string s = \"".encode_utf16().count() as u32
        );
        assert_eq!(
            index.compiler_byte_column(1, (pos.character + 1) as u32),
            pos.character
        );
    }

    #[test]
    fn line_index_finds_crlf_line_starts() {
        let index = LineIndex::new("a\r\nb\r\n");
        assert_eq!(
            index.position(3),
            TextPosition {
                line: 1,
                character: 0
            }
        );
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(strip_ansi("\x1b[31merror\x1b[0m"), "error");
    }
}
