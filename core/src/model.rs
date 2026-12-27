use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "CppEditor";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CompilerSource {
    System,
    Local,
    SystemManaged,
    Loaded,
}

impl CompilerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            CompilerSource::System => "system",
            CompilerSource::Local => "local",
            CompilerSource::SystemManaged => "systemManaged",
            CompilerSource::Loaded => "loaded",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CompilerFamily {
    Gcc,
    Clang,
}

impl CompilerFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            CompilerFamily::Gcc => "gcc",
            CompilerFamily::Clang => "clang",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            CompilerFamily::Gcc => "GCC",
            CompilerFamily::Clang => "Clang",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompilerInfo {
    pub id: String,
    pub path: String,
    pub name: String,
    pub family: CompilerFamily,
    pub version: String,
    pub version_tuple: [u32; 3],
    pub source: CompilerSource,
    pub label: String,
}

impl CompilerInfo {
    pub fn version_string(&self) -> String {
        format!(
            "{}.{}.{}",
            self.version_tuple[0], self.version_tuple[1], self.version_tuple[2]
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClangdInfo {
    pub id: String,
    pub path: String,
    pub version: String,
    pub version_major: u32,
    pub source: CompilerSource,
    pub bundled: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TextPosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

impl TextRange {
    pub fn zero() -> Self {
        Self {
            start: TextPosition {
                line: 0,
                character: 0,
            },
            end: TextPosition {
                line: 0,
                character: 0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub file: String,
    pub range: TextRange,
    pub severity: Severity,
    pub source: String,
    pub code: Option<String>,
    pub message: String,
    /// Category for warnings: simplify | safety | performance | macro | other.
    pub category: Option<String>,
    pub explanation: Option<String>,
    pub version: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WarningCategory {
    Simplify,
    Safety,
    Performance,
    Macro,
    Other,
}

impl WarningCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            WarningCategory::Simplify => "simplify",
            WarningCategory::Safety => "safety",
            WarningCategory::Performance => "performance",
            WarningCategory::Macro => "macro",
            WarningCategory::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WarningCategory::Simplify => "更简洁",
            WarningCategory::Safety => "安全",
            WarningCategory::Performance => "性能",
            WarningCategory::Macro => "宏",
            WarningCategory::Other => "其他警告",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionDto {
    pub id: String,
    pub rule_id: String,
    pub title: String,
    pub message: String,
    pub explanation: String,
    pub category: WarningCategory,
    pub source: String,
    pub range: TextRange,
    pub edit: Option<SuggestionEdit>,
    pub auto_applicable: bool,
    pub doc_version: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionEdit {
    pub range: TextRange,
    pub new_text: String,
}
