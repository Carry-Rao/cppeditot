use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{broadcast, oneshot, Mutex as TokioMutex};
use tokio::task::JoinHandle;
use url::Url;
use walkdir::WalkDir;

use crate::build::{standard_flag, warning_flags};
use crate::files::PathGuard;
use crate::model::{
    ClangdInfo, CompilerSource, Diagnostic, Severity, SuggestionEdit, TextPosition, TextRange,
};
use crate::util::LineIndex;
use crate::warnings::{classify_warning, normalize_code};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const WORKSPACE_FILE_LIMIT: usize = 5_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItemDto {
    pub label: String,
    pub kind: Option<u32>,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub sort_text: Option<String>,
    pub filter_text: Option<String>,
    pub insert_text: Option<String>,
    pub insert_text_format: Option<u32>,
    pub text_edit: Option<SuggestionEdit>,
    pub deprecated: bool,
    pub preselect: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionResultDto {
    pub items: Vec<CompletionItemDto>,
    pub incomplete: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LspEvent {
    Diagnostics {
        uri: String,
        file: String,
        version: Option<i64>,
        diagnostics: Vec<Diagnostic>,
    },
    Exited {
        message: String,
    },
}

fn parse_range(value: &Value) -> Option<TextRange> {
    let start = value.get("start")?;
    let end = value.get("end")?;
    Some(TextRange {
        start: TextPosition {
            line: start.get("line")?.as_u64()? as u32,
            character: start.get("character")?.as_u64()? as u32,
        },
        end: TextPosition {
            line: end.get("line")?.as_u64()? as u32,
            character: end.get("character")?.as_u64()? as u32,
        },
    })
}

fn parse_text_edit(value: &Value) -> Option<SuggestionEdit> {
    let new_text = value.get("newText")?.as_str()?.to_string();
    if let Some(range) = value.get("range").and_then(parse_range) {
        return Some(SuggestionEdit { range, new_text });
    }
    if let Some(range) = value.get("replace").and_then(parse_range) {
        return Some(SuggestionEdit { range, new_text });
    }
    if let Some(range) = value.get("insert").and_then(parse_range) {
        return Some(SuggestionEdit { range, new_text });
    }
    None
}

fn documentation_to_string(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return Some(s.to_string());
    }
    value
        .get("value")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn item_text_edit(
    item: &Value,
    default_range: Option<&TextRange>,
    insert_format: Option<u32>,
) -> Option<SuggestionEdit> {
    if let Some(edit) = item.get("textEdit") {
        if let Some(parsed) = parse_text_edit(edit) {
            return Some(parsed);
        }
    }
    let range = default_range?;
    let insert = item
        .get("insertText")
        .and_then(|v| v.as_str())
        .or_else(|| item.get("label").and_then(|v| v.as_str()))?;
    let _ = insert_format;
    Some(SuggestionEdit {
        range: *range,
        new_text: insert.to_string(),
    })
}

fn parse_completion_item(
    item: &Value,
    default_range: Option<&TextRange>,
    default_insert_format: Option<u32>,
) -> Option<CompletionItemDto> {
    let label = item.get("label")?.as_str()?.to_string();
    let documentation = item.get("documentation").and_then(documentation_to_string);
    let deprecated = item
        .get("deprecated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || item
            .get("tags")
            .and_then(|v| v.as_array())
            .map(|tags| tags.iter().any(|t| t.as_u64() == Some(1)))
            .unwrap_or(false);
    let text_edit = item_text_edit(item, default_range, default_insert_format);
    let insert_text_format = item
        .get("insertTextFormat")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .or(default_insert_format);
    Some(CompletionItemDto {
        label,
        kind: item.get("kind").and_then(|v| v.as_u64()).map(|v| v as u32),
        detail: item
            .get("detail")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        documentation,
        sort_text: item
            .get("sortText")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        filter_text: item
            .get("filterText")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        insert_text: item
            .get("insertText")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        insert_text_format,
        text_edit,
        deprecated,
        preselect: item
            .get("preselect")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

fn map_completion_result(value: &Value) -> CompletionResultDto {
    let (items_value, incomplete) =
        if let Some(items) = value.get("items").and_then(|v| v.as_array()) {
            (
                items,
                value
                    .get("isIncomplete")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            )
        } else if let Some(items) = value.as_array() {
            (items, false)
        } else {
            return CompletionResultDto {
                items: Vec::new(),
                incomplete: false,
            };
        };
    let defaults = value.get("itemDefaults");
    let default_range = defaults.and_then(|d| d.get("editRange")).and_then(|r| {
        parse_range(r)
            .or_else(|| r.get("insert").and_then(parse_range))
            .or_else(|| r.get("replace").and_then(parse_range))
    });
    let default_insert_format = defaults
        .and_then(|d| d.get("insertTextFormat"))
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    let mut items: Vec<CompletionItemDto> = items_value
        .iter()
        .filter_map(|item| {
            parse_completion_item(item, default_range.as_ref(), default_insert_format)
        })
        .collect();
    let cap = 500;
    if items.len() > cap {
        items.truncate(cap);
    }
    CompletionResultDto { items, incomplete }
}

fn uri_to_path(uri: &str) -> String {
    Url::parse(uri)
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| uri.to_string())
}

fn path_to_uri(path: &Path) -> String {
    Url::from_file_path(path)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}

fn map_publish_diagnostics(params: &Value) -> Option<LspEvent> {
    let uri = params.get("uri")?.as_str()?.to_string();
    let file = uri_to_path(&uri);
    let version = params.get("version").and_then(|v| v.as_i64());
    let mut out = Vec::new();
    for raw in params.get("diagnostics")?.as_array()? {
        let Some(range) = raw.get("range").and_then(parse_range) else {
            continue;
        };
        let severity_num = raw.get("severity").and_then(|v| v.as_u64()).unwrap_or(1);
        let severity = match severity_num {
            2 => Severity::Warning,
            3 => Severity::Info,
            4 => Severity::Hint,
            _ => Severity::Error,
        };
        // Notes/information are not actionable problems. Keep only errors and warnings.
        if matches!(severity, Severity::Info | Severity::Hint) {
            continue;
        }
        let code = raw.get("code").and_then(|c| {
            if let Some(s) = c.as_str() {
                Some(normalize_code(s))
            } else if c.is_number() {
                Some(c.to_string())
            } else {
                None
            }
        });
        let message = raw
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        let (category, explanation) = if matches!(severity, Severity::Warning) {
            let (category, explanation) = classify_warning(code.as_deref(), &message);
            (Some(category.as_str().to_string()), explanation)
        } else {
            (None, None)
        };
        out.push(Diagnostic {
            file: file.clone(),
            range,
            severity,
            source: "clangd".to_string(),
            code,
            message,
            category,
            explanation,
            version,
        });
    }
    Some(LspEvent::Diagnostics {
        uri,
        file,
        version,
        diagnostics: out,
    })
}

fn parse_clangd_version(text: &str) -> Option<(String, u32)> {
    let captures = regex::Regex::new(r"clangd version (\d+)\.(\d+)(?:\.(\d+))?")
        .ok()?
        .captures(text)?;
    let major: u32 = captures.get(1)?.as_str().parse().ok()?;
    let minor: u32 = captures.get(2)?.as_str().parse().ok()?;
    let patch: u32 = captures
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    Some((format!("{major}.{minor}.{patch}"), major))
}

/// Validate a clangd executable by running `clangd --version`.
pub fn probe_clangd(path: &Path, source: CompilerSource) -> Result<ClangdInfo, String> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if !path.is_file() {
        return Err("clangd 文件不存在".to_string());
    }
    let output = std::process::Command::new(&path)
        .arg("--version")
        .output()
        .map_err(|e| format!("无法运行 clangd: {e}"))?;
    if !output.status.success() {
        return Err("clangd --version 执行失败".to_string());
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let (version, version_major) =
        parse_clangd_version(&combined).ok_or_else(|| "无法解析 clangd 版本".to_string())?;
    Ok(ClangdInfo {
        id: path.to_string_lossy().to_string(),
        path: path.to_string_lossy().to_string(),
        version,
        version_major,
        source,
        bundled: false,
    })
}

fn clangd_names() -> Vec<String> {
    let mut names = vec!["clangd".to_string()];
    for version in (6..=32).rev() {
        names.push(format!("clangd-{version}"));
    }
    if cfg!(windows) {
        names = names.into_iter().map(|n| format!("{n}.exe")).collect();
    }
    names
}

fn clangd_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    #[cfg(unix)]
    {
        dirs.extend([
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/opt/homebrew/opt/llvm/bin"),
            PathBuf::from("/usr/local/opt/llvm/bin"),
            PathBuf::from("/opt/local/bin"),
        ]);
    }
    #[cfg(target_os = "windows")]
    {
        for var in ["ProgramFiles", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(var) {
                let root = PathBuf::from(root);
                dirs.push(root.join("LLVM").join("bin"));
                dirs.push(root.join("msys64").join("clang64").join("bin"));
                dirs.push(root.join("msys64").join("ucrt64").join("bin"));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

/// Find usable clangd binaries. Extra paths may point directly to a clangd executable
/// (for example a downloaded copy or a user-picked binary); they are always probed.
pub fn detect_clangd(extra_paths: &[PathBuf]) -> Vec<ClangdInfo> {
    let names = clangd_names();
    let mut candidates: Vec<(PathBuf, CompilerSource)> = Vec::new();
    for dir in clangd_search_dirs() {
        for name in &names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                candidates.push((candidate, CompilerSource::System));
            }
        }
    }
    for p in extra_paths {
        if p.is_file() {
            candidates.push((p.clone(), CompilerSource::Loaded));
        } else if p.is_dir() {
            for name in &names {
                let candidate = p.join(name);
                if candidate.is_file() {
                    candidates.push((candidate, CompilerSource::Loaded));
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (path, source) in candidates {
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert(canonical) {
            continue;
        }
        if let Ok(info) = probe_clangd(&path, source) {
            out.push(info);
        }
    }
    out.sort_by(|a, b| {
        b.version_major
            .cmp(&a.version_major)
            .then(a.path.cmp(&b.path))
    });
    out
}

fn collect_workspace_sources(root: &Path) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    for entry in WalkDir::new(root)
        .max_depth(12)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "node_modules" | "target" | "build" | "dist" | ".cache" | ".cppeditor"
            )
        })
        .flatten()
    {
        if sources.len() >= WORKSPACE_FILE_LIMIT {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("cpp") | Some("cc") | Some("cxx")) {
            sources.push(path.to_path_buf());
        }
    }
    sources.sort();
    sources
}

/// Ask the compiler which directory holds its builtin headers (stddef.h, stdarg.h,
/// ...). Clangd normally supplies its own copies, but a clangd-only installation
/// may not include a clang resource directory. Adding the compiler's headers with
/// `-idirafter` makes them a low-priority fallback; clangd still prefers its own
/// builtin headers whenever they exist.
fn compiler_builtin_include(compiler: &Path) -> Option<PathBuf> {
    let output = std::process::Command::new(compiler)
        .arg("-print-file-name=include")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() || value == "include" {
        return None;
    }
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        path
    } else {
        compiler.parent()?.join(path)
    };
    path.is_dir().then_some(path)
}

pub fn write_compile_commands(
    workspace_root: &Path,
    session_dir: &Path,
    compiler: &Path,
    standard: &str,
    warning_profile: &str,
) -> Result<PathBuf, String> {
    let std_flag = standard_flag(standard)?;
    std::fs::create_dir_all(session_dir).map_err(|e| format!("无法创建 LSP 缓存目录: {e}"))?;
    let builtin_include = compiler_builtin_include(compiler);
    let mut entries = Vec::new();
    for source in collect_workspace_sources(workspace_root) {
        let source = std::fs::canonicalize(&source).unwrap_or(source);
        let directory = source.parent().unwrap_or(workspace_root).to_path_buf();
        let object = directory.join(format!(
            "{}.o",
            source
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("source")
        ));
        let mut arguments: Vec<String> =
            vec![compiler.to_string_lossy().to_string(), std_flag.to_string()];
        arguments.extend(
            warning_flags(warning_profile)
                .into_iter()
                .map(|s| s.to_string()),
        );
        arguments.push("-c".to_string());
        arguments.push(source.to_string_lossy().to_string());
        arguments.push("-o".to_string());
        arguments.push(object.to_string_lossy().to_string());
        if let Some(builtin) = &builtin_include {
            arguments.push("-idirafter".to_string());
            arguments.push(builtin.to_string_lossy().to_string());
        }
        entries.push(json!({
            "directory": directory.to_string_lossy(),
            "arguments": arguments,
            "file": source.to_string_lossy(),
            "output": object.to_string_lossy()
        }));
    }
    let path = session_dir.join("compile_commands.json");
    let data =
        serde_json::to_string_pretty(&entries).map_err(|e| format!("无法生成编译数据库: {e}"))?;
    std::fs::write(&path, data).map_err(|e| format!("无法写入编译数据库: {e}"))?;
    Ok(path)
}

fn split_frame(buffer: &[u8]) -> Option<(usize, usize)> {
    // Returns (header_end, content_length). header_end points after the blank line.
    let header_end = buffer.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let headers = std::str::from_utf8(&buffer[..header_end]).ok()?;
    let length = headers.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("Content-Length") {
            value.trim().parse::<usize>().ok()
        } else {
            None
        }
    })?;
    Some((header_end, length))
}

struct Pending {
    sender: oneshot::Sender<Result<Value, String>>,
}

pub struct LspClient {
    stdin: Arc<TokioMutex<ChildStdin>>,
    pending: Arc<StdMutex<HashMap<i64, Pending>>>,
    next_id: AtomicI64,
    events: broadcast::Sender<LspEvent>,
    child: StdMutex<Option<Child>>,
    readers: StdMutex<Vec<JoinHandle<()>>>,
    documents: StdMutex<HashMap<String, (i64, String)>>,
}

impl LspClient {
    pub async fn start(
        clangd: &Path,
        workspace_root: &Path,
        compile_commands_dir: &Path,
        compiler: &Path,
    ) -> Result<Self, String> {
        let root = std::fs::canonicalize(workspace_root)
            .map_err(|e| format!("无法解析工作区路径: {e}"))?;
        let root_uri = path_to_uri(&root);
        // Ignore the user's ~/.config/clangd/config.yaml. It may inject -std or
        // include flags that silently override the editor's selected C++ standard.
        // Project-local .clangd files are still honoured.
        let isolated_config = compile_commands_dir.join("clangd-config");
        let _ = std::fs::create_dir_all(&isolated_config);
        let query_driver = format!("--query-driver={}", compiler.to_string_lossy());
        let debug_lsp = std::env::var_os("CPPEDITOR_LSP_STDERR").is_some();
        let args = vec![
            format!(
                "--compile-commands-dir={}",
                compile_commands_dir.to_string_lossy()
            ),
            query_driver,
            "--background-index=0".to_string(),
            "--header-insertion=never".to_string(),
            "--function-arg-placeholders=1".to_string(),
            "--completion-style=detailed".to_string(),
            if debug_lsp {
                "--log=verbose".to_string()
            } else {
                "--log=error".to_string()
            },
        ];
        if debug_lsp {
            eprintln!(
                "[cppeditor] spawning {} (cwd={}): {:?}",
                clangd.display(),
                root.display(),
                args
            );
        }
        // clangd discovers the compiler's system include paths by parsing GCC's
        // `-v` output. Those markers are localised; under a non-English locale the
        // extraction fails and standard headers such as stddef.h appear missing.
        // Keep clangd (and its compiler-probe children) in the C locale.
        let mut child = Command::new(clangd)
            .args(&args)
            .current_dir(&root)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .env("XDG_CONFIG_HOME", &isolated_config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("无法启动 clangd ({}): {e}", clangd.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "clangd 没有 stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "clangd 没有 stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "clangd 没有 stderr".to_string())?;
        let (events, _) = broadcast::channel(128);
        let pending: Arc<StdMutex<HashMap<i64, Pending>>> = Arc::new(StdMutex::new(HashMap::new()));
        let stdin = Arc::new(TokioMutex::new(stdin));
        let client = Self {
            stdin: stdin.clone(),
            pending: pending.clone(),
            next_id: AtomicI64::new(1),
            events: events.clone(),
            child: StdMutex::new(Some(child)),
            readers: StdMutex::new(Vec::new()),
            documents: StdMutex::new(HashMap::new()),
        };

        // Drain stderr so clangd can never block on a full pipe.
        let stderr_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                // clangd --log=error only; diagnostics are delivered through LSP.
                if std::env::var_os("CPPEDITOR_LSP_STDERR").is_some() {
                    eprint!("clangd: {line}");
                }
                line.clear();
            }
        });

        let stdout_handle = tokio::spawn(run_reader(stdout, pending, events, stdin.clone()));
        client.readers.lock().unwrap().push(stderr_handle);
        client.readers.lock().unwrap().push(stdout_handle);

        let init_params = json!({
            "processId": null,
            "clientInfo": { "name": "CppEditor", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": root_uri,
            "workspaceFolders": [{ "uri": root_uri, "name": root.file_name().and_then(|n| n.to_str()).unwrap_or("workspace") }],
            "capabilities": {
                "textDocument": {
                    "completion": {
                        "completionItem": {
                            "snippetSupport": true,
                            "documentationFormat": ["markdown", "plaintext"],
                            "insertReplaceSupport": true,
                            "resolveSupport": { "properties": ["documentation", "detail"] },
                            "labelDetailsSupport": true
                        },
                        "contextSupport": true
                    },
                    "publishDiagnostics": { "versionSupport": true, "relatedInformation": false }
                },
                "workspace": { "configuration": false, "workspaceFolders": true }
            },
            "initializationOptions": {}
        });
        match client.request("initialize", init_params).await {
            Ok(_) => {}
            Err(error) => {
                client.stop().await;
                return Err(format!("clangd 初始化失败: {error}"));
            }
        }
        client.notify("initialized", json!({})).await?;
        Ok(client)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LspEvent> {
        self.events.subscribe()
    }

    pub async fn stop(&self) {
        let child = self.child.lock().unwrap().take();
        if let Some(mut child) = child {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        let handles: Vec<JoinHandle<()>> = self.readers.lock().unwrap().drain(..).collect();
        for handle in handles {
            handle.abort();
        }
    }

    async fn send_raw(&self, message: &Value) -> Result<(), String> {
        let body = serde_json::to_vec(message).map_err(|e| format!("无法序列化 LSP 消息: {e}"))?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(header.as_bytes())
            .await
            .map_err(|e| format!("写入 clangd 失败: {e}"))?;
        stdin
            .write_all(&body)
            .await
            .map_err(|e| format!("写入 clangd 失败: {e}"))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("写入 clangd 失败: {e}"))?;
        Ok(())
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, Pending { sender });
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = self.send_raw(&message).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(error);
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("clangd 连接已关闭".to_string()),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                let _ = self
                    .send_raw(&json!({ "jsonrpc": "2.0", "method": "$/cancelRequest", "params": { "id": id } }))
                    .await;
                Err(format!("clangd 请求 {method} 超时"))
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send_raw(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await
    }

    pub async fn did_open(
        &self,
        uri: &str,
        language_id: &str,
        text: &str,
        version: i64,
    ) -> Result<(), String> {
        self.documents
            .lock()
            .unwrap()
            .insert(uri.to_string(), (version, text.to_string()));
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": { "uri": uri, "languageId": language_id, "version": version, "text": text }
            }),
        )
        .await
    }

    pub async fn did_change(&self, uri: &str, text: &str, version: i64) -> Result<(), String> {
        let (old_version, old_text) = {
            let docs = self.documents.lock().unwrap();
            docs.get(uri)
                .cloned()
                .ok_or_else(|| "文档尚未打开".to_string())?
        };
        if version <= old_version {
            return Ok(());
        }
        if old_text == text {
            if let Some(entry) = self.documents.lock().unwrap().get_mut(uri) {
                entry.0 = version;
            }
            return Ok(());
        }
        let index = LineIndex::new(&old_text);
        let end = index.position(old_text.len());
        self.documents
            .lock()
            .unwrap()
            .insert(uri.to_string(), (version, text.to_string()));
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": end.line, "character": end.character }
                    },
                    "text": text
                }]
            }),
        )
        .await
    }

    pub async fn did_close(&self, uri: &str) -> Result<(), String> {
        self.documents.lock().unwrap().remove(uri);
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )
        .await
    }

    pub async fn completion(
        &self,
        uri: &str,
        line: u32,
        character: u32,
    ) -> Result<CompletionResultDto, String> {
        let result = self
            .request(
                "textDocument/completion",
                json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": line, "character": character },
                    "context": { "triggerKind": 1 }
                }),
            )
            .await?;
        Ok(map_completion_result(&result))
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
        if let Ok(readers) = self.readers.lock() {
            for handle in readers.iter() {
                handle.abort();
            }
        }
    }
}

async fn run_reader(
    stdout: ChildStdout,
    pending: Arc<StdMutex<HashMap<i64, Pending>>>,
    events: broadcast::Sender<LspEvent>,
    stdin: Arc<TokioMutex<ChildStdin>>,
) {
    let mut reader = BufReader::new(stdout);
    let mut buffer: Vec<u8> = Vec::new();
    let mut temp = [0u8; 8192];
    loop {
        let read = match reader.read(&mut temp).await {
            Ok(n) => n,
            Err(_) => break,
        };
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&temp[..read]);
        loop {
            let Some((header_end, length)) = split_frame(&buffer) else {
                break;
            };
            if buffer.len() < header_end + length {
                break;
            }
            let body = buffer[header_end..header_end + length].to_vec();
            buffer.drain(..header_end + length);
            let Ok(message) = serde_json::from_slice::<Value>(&body) else {
                continue;
            };
            if let (Some(id), Some(method)) = (message.get("id"), message.get("method")) {
                // A request from clangd. None of its requests are needed by this client;
                // reply with null so the server never waits forever.
                let _ = method;
                let response = json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null });
                let bytes = serde_json::to_vec(&response).unwrap_or_default();
                let header = format!("Content-Length: {}\r\n\r\n", bytes.len());
                let mut input = stdin.lock().await;
                let _ = input.write_all(header.as_bytes()).await;
                let _ = input.write_all(&bytes).await;
                let _ = input.flush().await;
            } else if let Some(id) = message.get("id").and_then(|v| v.as_i64()) {
                let result = if let Some(error) = message.get("error") {
                    Err(error
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("LSP error")
                        .to_string())
                } else {
                    Ok(message.get("result").cloned().unwrap_or(Value::Null))
                };
                if let Some(pending) = pending.lock().unwrap().remove(&id) {
                    let _ = pending.sender.send(result);
                }
            } else if message.get("method").and_then(|m| m.as_str())
                == Some("textDocument/publishDiagnostics")
            {
                if let Some(params) = message.get("params") {
                    if let Some(event) = map_publish_diagnostics(params) {
                        let _ = events.send(event);
                    }
                }
            }
        }
    }
    let mut map = pending.lock().unwrap();
    for (_, entry) in map.drain() {
        let _ = entry.sender.send(Err("clangd 进程已退出".to_string()));
    }
    let _ = events.send(LspEvent::Exited {
        message: "clangd 进程已退出，实时诊断和补全已停止".to_string(),
    });
}

/// Convenience helper for Tauri: create the app-cache compile database and start clangd.
pub async fn start_lsp(
    clangd: &Path,
    workspace_root: &Path,
    compiler: &Path,
    standard: &str,
    warning_profile: &str,
    cache_dir: &Path,
) -> Result<LspClient, String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(workspace_root.to_string_lossy().as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    let session_dir = cache_dir.join("lsp").join(&digest[..16]);
    write_compile_commands(
        workspace_root,
        &session_dir,
        compiler,
        standard,
        warning_profile,
    )?;
    LspClient::start(clangd, workspace_root, &session_dir, compiler).await
}

pub fn file_uri(path: &Path) -> String {
    path_to_uri(path)
}

pub fn guard_uri_path(guard: &PathGuard, path: &Path) -> Result<PathBuf, String> {
    guard.allowed_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version() {
        assert_eq!(
            parse_clangd_version("clangd version 22.1.6\n"),
            Some(("22.1.6".to_string(), 22))
        );
    }

    #[test]
    fn maps_lsp_completion_with_defaults() {
        let value = json!({
            "isIncomplete": true,
            "itemDefaults": {
                "editRange": { "start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3} },
                "insertTextFormat": 2
            },
            "items": [
                { "label": "push_back", "kind": 2, "detail": "void", "insertText": "push_back(${1:value})" }
            ]
        });
        let result = map_completion_result(&value);
        assert!(result.incomplete);
        assert_eq!(result.items.len(), 1);
        let item = &result.items[0];
        assert_eq!(item.label, "push_back");
        assert_eq!(item.insert_text_format, Some(2));
        let edit = item.text_edit.as_ref().unwrap();
        assert_eq!(edit.range.start.line, 1);
        assert_eq!(edit.range.end.character, 3);
    }

    #[test]
    fn maps_publish_diagnostics_and_categories() {
        let params = json!({
            "uri": "file:///tmp/main.cpp",
            "version": 7,
            "diagnostics": [
                {
                    "range": {"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 8}},
                    "severity": 2,
                    "code": "unused-variable",
                    "message": "unused variable 'x'",
                    "source": "clang"
                },
                {
                    "range": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 1}},
                    "severity": 1,
                    "message": "expected ';'"
                },
                {
                    "range": {"start": {"line": 4, "character": 0}, "end": {"line": 4, "character": 1}},
                    "severity": 4,
                    "message": "hint"
                }
            ]
        });
        let LspEvent::Diagnostics {
            diagnostics,
            version,
            ..
        } = map_publish_diagnostics(&params).unwrap()
        else {
            panic!("wrong event");
        };
        assert_eq!(version, Some(7));
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].category.as_deref(), Some("simplify"));
        assert_eq!(diagnostics[0].source, "clangd");
        assert_eq!(diagnostics[1].severity, Severity::Error);
    }

    #[test]
    fn creates_compile_commands_in_app_cache_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.cpp"), "int main(){}\n").unwrap();
        let compiler = PathBuf::from("/usr/bin/g++");
        let path =
            write_compile_commands(&root, &cache.join("lsp"), &compiler, "c++20", "standard")
                .unwrap();
        assert!(path.starts_with(&cache));
        assert!(!root.join("compile_commands.json").exists());
        assert!(!root.join(".clangd").exists());
        let data: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(data.as_array().unwrap().len(), 1);
    }

    /// Regression test for systems whose compiler messages are localised (for example
    /// `LANG=zh_CN.UTF-8`): clangd's --query-driver parser only understands GCC's
    /// English `-v` markers. Starting clangd with a C locale must still find the
    /// standard library headers; otherwise valid code is flooded with errors.
    #[tokio::test]
    async fn real_clangd_finds_system_headers() {
        use crate::compiler::detect_compilers;
        use crate::model::CompilerFamily;

        let Some(compiler) = detect_compilers(&[], &[], &[])
            .into_iter()
            .find(|c| c.family == CompilerFamily::Gcc)
        else {
            eprintln!("skipping real clangd test: no g++ available");
            return;
        };
        let Some(clangd) = detect_clangd(&[]).into_iter().next() else {
            eprintln!("skipping real clangd test: no clangd available");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        let source = "#include <iostream>\nint main() {\n    int unused = 0;\n    std::cout << \"hi\\n\";\n    return 0;\n}\n";
        let src = root.join("main.cpp");
        std::fs::write(&src, source).unwrap();
        let cache = tmp.path().join("cache");
        let client = start_lsp(
            &PathBuf::from(&clangd.path),
            &root,
            &PathBuf::from(&compiler.path),
            "c++20",
            "standard",
            &cache,
        )
        .await
        .expect("start clangd");
        let mut events = client.subscribe();
        let uri = file_uri(&src);
        client.did_open(&uri, "cpp", source, 1).await.unwrap();
        let diagnostics = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match events.recv().await {
                    Ok(LspEvent::Diagnostics { diagnostics, .. }) if !diagnostics.is_empty() => {
                        return Some(diagnostics);
                    }
                    Ok(_) => {}
                    Err(_) => return None,
                }
            }
        })
        .await
        .expect("clangd did not publish diagnostics in time")
        .expect("clangd channel closed");
        client.stop().await;
        let codes: Vec<String> = diagnostics
            .iter()
            .map(|d| d.code.clone().unwrap_or_default())
            .collect();
        assert!(
            diagnostics.iter().all(|d| d.severity != Severity::Error),
            "valid standard-library code produced clangd errors (is --query-driver finding GCC's headers?): {:?}",
            diagnostics
        );
        assert!(
            codes.iter().any(|code| code == "unused-variable"),
            "expected the unused-variable warning, got codes {:?}",
            codes
        );
    }

    #[test]
    fn guards_paths_using_shared_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let mut guard = PathGuard::new();
        guard.grant_root(&root).unwrap();
        // A not-yet-created file inside the workspace is allowed for new-file operations.
        assert!(guard_uri_path(&guard, &root.join("x.cpp")).is_ok());
        assert!(guard_uri_path(&guard, &tmp.path().join("outside.cpp")).is_err());
        std::fs::write(root.join("x.cpp"), "").unwrap();
        assert!(guard_uri_path(&guard, &root.join("x.cpp")).is_ok());
    }
}
