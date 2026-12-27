use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use cppeditor_core::build::{build_source, toolchain_child_env, BuildResult};
use cppeditor_core::compiler::{
    detect_compilers as core_detect_compilers, find_compilers_in_dir, probe_compiler,
};
use cppeditor_core::files::{self, FileEntry, FileReadResult, FileWriteResult, PathGuard};
use cppeditor_core::lsp::{
    detect_clangd as core_detect_clangd, probe_clangd, start_lsp, CompletionResultDto, LspClient,
};
use cppeditor_core::model::{ClangdInfo, CompilerSource};
use cppeditor_core::suggestions::{analyze_source as core_analyze_source, AnalysisResult};
use cppeditor_core::toolchain::{
    clangd_install_dir, install_clangd as core_install_clangd, install_gcc_local,
    install_gcc_system, installed_clangd, local_toolchains_root,
    platform_info as core_platform_info, system_toolchains_root, InstallProgress, PlatformInfo,
};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub compiler_path: Option<String>,
    pub standard: String,
    pub warning_profile: String,
    pub theme: String,
    pub font_size: u32,
    pub auto_analyze: bool,
    pub disabled_rules: Vec<String>,
    pub clangd_path: Option<String>,
    pub lsp_enabled: bool,
    pub last_workspace: Option<String>,
    pub loaded_compilers: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            compiler_path: None,
            standard: "c++20".into(),
            warning_profile: "standard".into(),
            theme: "dark".into(),
            font_size: 14,
            auto_analyze: true,
            // P1 is a readability-sensitive micro-optimisation; opt-in only.
            disabled_rules: vec!["P1".into()],
            clangd_path: None,
            lsp_enabled: true,
            last_workspace: None,
            loaded_compilers: Vec::new(),
        }
    }
}

impl Settings {
    fn sanitize(mut self) -> Result<Self, String> {
        if !matches!(
            self.standard.as_str(),
            "c++17" | "c++20" | "c++23" | "c++26"
        ) {
            return Err("不支持的 C++ 标准".into());
        }
        if !matches!(self.warning_profile.as_str(), "standard" | "strict") {
            return Err("不支持的警告配置".into());
        }
        if !matches!(self.theme.as_str(), "dark" | "light") {
            self.theme = "dark".into();
        }
        self.font_size = self.font_size.clamp(9, 32);
        let mut seen = std::collections::HashSet::new();
        self.disabled_rules.retain(|r| seen.insert(r.clone()));
        self.loaded_compilers.sort();
        self.loaded_compilers.dedup();
        Ok(self)
    }
}

// ---------------------------------------------------------------------------
// Runtime state
// ---------------------------------------------------------------------------

struct LspState {
    client: Arc<LspClient>,
    task: tokio::task::JoinHandle<()>,
}

struct ActiveRun {
    id: String,
    writer: Arc<StdMutex<Box<dyn Write + Send>>>,
    master: Arc<StdMutex<Box<dyn MasterPty + Send>>>,
    killer: Arc<StdMutex<Box<dyn ChildKiller + Send + Sync>>>,
    pid: Option<u32>,
}

impl ActiveRun {
    fn kill(&self) {
        if let Some(pid) = self.pid {
            kill_process_tree(pid);
        }
        if let Ok(mut killer) = self.killer.lock() {
            let _ = killer.kill();
        }
    }
}

struct AppState {
    settings: StdMutex<Settings>,
    settings_path: PathBuf,
    guard: StdMutex<PathGuard>,
    installing: AtomicBool,
    cancel_install: Arc<AtomicBool>,
    lsp: tokio::sync::Mutex<Option<LspState>>,
    run: tokio::sync::Mutex<Option<ActiveRun>>,
}

impl AppState {
    fn new(app: &AppHandle) -> Result<Self, String> {
        let config_dir = app
            .path()
            .app_config_dir()
            .map_err(|e| format!("无法定位配置目录: {e}"))?;
        fs::create_dir_all(&config_dir).map_err(|e| format!("无法创建配置目录: {e}"))?;
        let settings_path = config_dir.join("settings.json");
        let settings = load_settings(&settings_path);
        Ok(Self {
            settings: StdMutex::new(settings),
            settings_path,
            guard: StdMutex::new(PathGuard::new()),
            installing: AtomicBool::new(false),
            cancel_install: Arc::new(AtomicBool::new(false)),
            lsp: tokio::sync::Mutex::new(None),
            run: tokio::sync::Mutex::new(None),
        })
    }
}

fn load_settings(path: &Path) -> Settings {
    let Ok(raw) = fs::read_to_string(path) else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&raw) {
        Ok(settings) => settings.sanitize().unwrap_or_default(),
        Err(_) => {
            let backup = path.with_extension("json.invalid");
            let _ = fs::rename(path, backup);
            Settings::default()
        }
    }
}

fn save_settings_file(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录: {e}"))?;
    }
    let data =
        serde_json::to_string_pretty(settings).map_err(|e| format!("无法序列化设置: {e}"))?;
    fs::write(path, data).map_err(|e| format!("无法保存设置: {e}"))
}

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法定位应用数据目录: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建应用数据目录: {e}"))?;
    Ok(dir)
}

fn app_cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("无法定位应用缓存目录: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建应用缓存目录: {e}"))?;
    Ok(dir)
}

fn emit_progress(app: &AppHandle, progress: &InstallProgress) {
    let _ = app.emit("toolchain-progress", progress);
}

// ---------------------------------------------------------------------------
// Settings and platform commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    Ok(state.settings.lock().unwrap().clone())
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings, String> {
    let settings = settings.sanitize()?;
    save_settings_file(&state.settings_path, &settings)?;
    *state.settings.lock().unwrap() = settings.clone();
    Ok(settings)
}

#[tauri::command]
fn get_platform_info(app: AppHandle) -> Result<PlatformInfo, String> {
    let app_data = app_data_dir(&app)?;
    let mut info = core_platform_info(Some(&app_data));
    // macOS has no "system install" of GCC from this app.
    if info.os == "macos" {
        info.gcc_local_supported = false;
        info.gcc_system_supported = false;
    }
    Ok(info)
}

// ---------------------------------------------------------------------------
// Compiler discovery
// ---------------------------------------------------------------------------

#[tauri::command]
async fn detect_compilers(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<cppeditor_core::model::CompilerInfo>, String> {
    let app_data = app_data_dir(&app)?;
    let settings = state.settings.lock().unwrap().clone();
    let loaded: Vec<PathBuf> = settings
        .loaded_compilers
        .iter()
        .map(PathBuf::from)
        .collect();
    let app_data_clone = app_data.clone();
    let result = tokio::task::spawn_blocking(move || {
        let local_roots = vec![local_toolchains_root(&app_data_clone)];
        let system_roots = vec![system_toolchains_root()];
        core_detect_compilers(&local_roots, &system_roots, &loaded)
    })
    .await
    .map_err(|e| format!("探测编译器任务失败: {e}"))?;
    Ok(result)
}

#[tauri::command]
fn validate_compiler(path: String) -> Result<cppeditor_core::model::CompilerInfo, String> {
    probe_compiler(Path::new(&path), CompilerSource::Loaded)
}

#[tauri::command]
fn load_toolchain_dir(path: String) -> Result<Vec<cppeditor_core::model::CompilerInfo>, String> {
    let results = find_compilers_in_dir(Path::new(&path));
    if results.is_empty() {
        return Err("该目录中没有找到可用的 g++/clang++。请选择包含 bin/g++（Windows 为 bin/g++.exe）或相应工具链的目录。".into());
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// Install commands
// ---------------------------------------------------------------------------

fn detect_after_install(
    app: &AppHandle,
    mode: &str,
) -> Result<Vec<cppeditor_core::model::CompilerInfo>, String> {
    let app_data = app_data_dir(app)?;
    let local_roots = vec![local_toolchains_root(&app_data)];
    let system_roots = vec![system_toolchains_root()];
    let mut found = core_detect_compilers(&local_roots, &system_roots, &[]);
    if mode == "local" {
        found.retain(|c| c.source == CompilerSource::Local);
    } else {
        found.retain(|c| c.source == CompilerSource::SystemManaged);
    }
    Ok(found)
}

async fn install_toolchain_local(
    app: AppHandle,
    state: &AppState,
) -> Result<cppeditor_core::model::CompilerInfo, String> {
    let app_data = app_data_dir(&app)?;
    let cache = app_cache_dir(&app)?;
    let cancel = state.cancel_install.clone();
    let progress_handle = app.clone();
    let compiler = tokio::task::spawn_blocking(move || {
        install_gcc_local(&app_data, &cache, &cancel, &move |p| {
            emit_progress(&progress_handle, &p)
        })
    })
    .await
    .map_err(|e| format!("安装任务失败: {e}"))??;
    Ok(compiler)
}

#[cfg(target_os = "linux")]
async fn launch_system_installer() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位应用可执行文件: {e}"))?;
    let output = tokio::process::Command::new("pkexec")
        .arg(&exe)
        .arg("--install-gcc-system")
        .output()
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "未找到 pkexec；请安装 polkit，或改用“本地安装”/“加载指定目录”。".to_string()
            } else {
                format!("无法启动系统安装助手: {e}")
            }
        })?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        Err(if detail.is_empty() {
            "系统安装被取消或失败（未获得管理员授权）".to_string()
        } else {
            format!("系统安装失败: {detail}")
        })
    }
}

#[cfg(target_os = "windows")]
async fn launch_system_installer() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位应用可执行文件: {e}"))?;
    let escaped = exe.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$p = Start-Process -FilePath '{escaped}' -ArgumentList '--install-gcc-system' -Verb RunAs -Wait -PassThru; exit $p.ExitCode"
    );
    let output = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .await
        .map_err(|e| format!("无法启动管理员安装助手: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        Err(if detail.is_empty() {
            "系统安装被取消或失败（未获得管理员授权）".to_string()
        } else {
            format!("系统安装失败: {detail}")
        })
    }
}

#[cfg(target_os = "macos")]
async fn launch_system_installer() -> Result<(), String> {
    Err("macOS 本版本不自动安装 GCC 16；请安装 Xcode Command Line Tools（使用系统 clang++），或通过“加载指定目录”使用已有工具链。".to_string())
}

#[tauri::command]
async fn install_toolchain(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
) -> Result<cppeditor_core::model::CompilerInfo, String> {
    if state.installing.swap(true, Ordering::SeqCst) {
        return Err("已有安装任务正在进行".into());
    }
    state.cancel_install.store(false, Ordering::SeqCst);
    let outcome = async {
        match mode.as_str() {
            "local" => install_toolchain_local(app.clone(), &state).await,
            "system" => {
                emit_progress(
                    &app,
                    &InstallProgress {
                        stage: "authorizing".into(),
                        message: "正在请求管理员授权并安装到系统目录".into(),
                        downloaded: None,
                        total: None,
                    },
                );
                launch_system_installer().await?;
                let found = detect_after_install(&app, "system")?;
                let compiler = found.into_iter().next().ok_or_else(|| {
                    "系统安装结束，但未找到可用的 GCC 16；请检查访问权限或磁盘空间".to_string()
                })?;
                emit_progress(
                    &app,
                    &InstallProgress {
                        stage: "done".into(),
                        message: format!("系统安装完成：{}", compiler.label),
                        downloaded: None,
                        total: None,
                    },
                );
                Ok(compiler)
            }
            _ => Err(format!("未知的安装方式: {mode}")),
        }
    }
    .await;
    state.installing.store(false, Ordering::SeqCst);
    outcome
}

#[tauri::command]
fn cancel_install(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_install.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn install_clangd(app: AppHandle, state: State<'_, AppState>) -> Result<ClangdInfo, String> {
    if state.installing.swap(true, Ordering::SeqCst) {
        return Err("已有安装任务正在进行".into());
    }
    state.cancel_install.store(false, Ordering::SeqCst);
    let result = async {
        let app_data = app_data_dir(&app)?;
        let cache = app_cache_dir(&app)?;
        let cancel = state.cancel_install.clone();
        let progress_handle = app.clone();
        let info = tokio::task::spawn_blocking(move || {
            core_install_clangd(&app_data, &cache, &cancel, &move |p| {
                emit_progress(&progress_handle, &p)
            })
        })
        .await
        .map_err(|e| format!("clangd 安装任务失败: {e}"))??;
        Ok(info)
    }
    .await;
    state.installing.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
fn detect_clangd(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<ClangdInfo>, String> {
    let app_data = app_data_dir(&app)?;
    let settings = state.settings.lock().unwrap().clone();
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(path) = settings.clangd_path.as_ref() {
        extra.push(PathBuf::from(path));
    }
    if let Some(info) = installed_clangd(&app_data) {
        extra.push(PathBuf::from(info.path));
    }
    if let Some(compiler) = settings.compiler_path.as_ref() {
        if let Some(parent) = Path::new(compiler).parent() {
            extra.push(parent.to_path_buf());
        }
    }
    let mut found = core_detect_clangd(&extra);
    // The installed copy under app data is Local even if a generic scan found it elsewhere.
    for info in found.iter_mut() {
        if Path::new(&info.path).starts_with(clangd_install_dir(&app_data)) {
            info.source = CompilerSource::Local;
        }
    }
    Ok(found)
}

#[tauri::command]
fn validate_clangd(path: String) -> Result<ClangdInfo, String> {
    probe_clangd(Path::new(&path), CompilerSource::Loaded)
}

// ---------------------------------------------------------------------------
// Workspace and file commands
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceInfo {
    root: String,
    entries: Vec<FileEntry>,
}

#[tauri::command]
fn grant_workspace(state: State<'_, AppState>, path: String) -> Result<WorkspaceInfo, String> {
    let mut guard = state.guard.lock().unwrap();
    let requested = Path::new(&path);
    guard.grant_root(requested)?;
    let canonical = guard.allowed_path(requested)?;
    let entries = files::list_directory(&canonical)?;
    Ok(WorkspaceInfo {
        root: canonical.to_string_lossy().to_string(),
        entries,
    })
}

#[tauri::command]
fn grant_file(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let mut guard = state.guard.lock().unwrap();
    guard.grant_file(Path::new(&path))
}

fn ensure_allowed(state: &State<'_, AppState>, path: &str) -> Result<PathBuf, String> {
    let guard = state.guard.lock().unwrap();
    guard.allowed_path(Path::new(path))
}

#[tauri::command]
fn list_dir(state: State<'_, AppState>, path: String) -> Result<Vec<FileEntry>, String> {
    let path = ensure_allowed(&state, &path)?;
    if !path.is_dir() {
        return Err("路径不是目录".into());
    }
    files::list_directory(&path)
}

#[tauri::command]
fn read_file(state: State<'_, AppState>, path: String) -> Result<FileReadResult, String> {
    let path = ensure_allowed(&state, &path)?;
    files::read_text_file(&path)
}

#[tauri::command]
fn write_file(
    state: State<'_, AppState>,
    path: String,
    content: String,
    eol: String,
    bom: bool,
    expected_mtime_ms: Option<i64>,
) -> Result<FileWriteResult, String> {
    let path = ensure_allowed(&state, &path)?;
    files::write_text_file(&path, &content, &eol, bom, expected_mtime_ms)
}

#[tauri::command]
fn create_path(state: State<'_, AppState>, path: String, is_dir: bool) -> Result<(), String> {
    let path = ensure_allowed(&state, &path)?;
    if path.exists() {
        return Err("目标路径已存在".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建父目录: {e}"))?;
    }
    if is_dir {
        fs::create_dir(&path).map_err(|e| format!("无法创建目录: {e}"))?;
    } else {
        fs::write(&path, b"").map_err(|e| format!("无法创建文件: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn rename_path(state: State<'_, AppState>, from: String, to: String) -> Result<(), String> {
    let from_path = ensure_allowed(&state, &from)?;
    let to_path = ensure_allowed(&state, &to)?;
    {
        let guard = state.guard.lock().unwrap();
        if guard.roots().iter().any(|root| root == &from_path) {
            return Err("不能重命名已打开的工作区根目录".into());
        }
    }
    files::rename_path(&from_path, &to_path)
}

#[tauri::command]
fn delete_path(state: State<'_, AppState>, path: String, recursive: bool) -> Result<(), String> {
    let path = ensure_allowed(&state, &path)?;
    {
        let guard = state.guard.lock().unwrap();
        if guard.roots().iter().any(|root| root == &path) {
            return Err("不能删除已打开的工作区根目录".into());
        }
    }
    files::remove_path(&path, recursive)
}

// ---------------------------------------------------------------------------
// Local analysis
// ---------------------------------------------------------------------------

#[tauri::command]
fn analyze_source(path: Option<String>, text: String, doc_version: u32) -> AnalysisResult {
    core_analyze_source(path.as_deref(), &text, doc_version)
}

// ---------------------------------------------------------------------------
// LSP
// ---------------------------------------------------------------------------

async fn stop_lsp(state: &AppState) {
    let old = state.lsp.lock().await.take();
    if let Some(old) = old {
        old.task.abort();
        old.client.stop().await;
    }
}

#[tauri::command]
async fn lsp_start(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_root: String,
    compiler_path: String,
    standard: String,
    warning_profile: String,
    clangd_path: String,
) -> Result<(), String> {
    let mut slot = state.lsp.lock().await;
    if let Some(old) = slot.take() {
        old.task.abort();
        old.client.stop().await;
    }
    let root = PathBuf::from(workspace_root);
    let compiler = PathBuf::from(compiler_path);
    let clangd = PathBuf::from(clangd_path);
    if !root.is_dir() {
        return Err("LSP 工作区目录不存在".into());
    }
    if !compiler.is_file() {
        return Err("所选编译器不存在，无法启动 clangd".into());
    }
    if !clangd.is_file() {
        return Err("clangd 可执行文件不存在".into());
    }
    let cache = app_cache_dir(&app)?;
    let client = start_lsp(
        &clangd,
        &root,
        &compiler,
        &standard,
        &warning_profile,
        &cache,
    )
    .await
    .map_err(|e| format!("启动 clangd 失败: {e}"))?;
    let client = Arc::new(client);
    let mut rx = client.subscribe();
    let app_for_events = app.clone();
    let task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let _ = app_for_events.emit("lsp-event", event);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    *slot = Some(LspState { client, task });
    Ok(())
}

#[tauri::command]
async fn lsp_stop(state: State<'_, AppState>) -> Result<(), String> {
    stop_lsp(&state).await;
    Ok(())
}

async fn with_lsp_client<T, F, Fut>(state: &AppState, f: F) -> Result<T, String>
where
    F: FnOnce(Arc<LspClient>) -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let client = {
        let slot = state.lsp.lock().await;
        slot.as_ref()
            .map(|s| s.client.clone())
            .ok_or_else(|| "clangd 尚未启动".to_string())?
    };
    f(client).await
}

#[tauri::command]
async fn lsp_open(
    state: State<'_, AppState>,
    uri: String,
    language_id: String,
    text: String,
    version: i64,
) -> Result<(), String> {
    with_lsp_client(&state, |client| async move {
        client.did_open(&uri, &language_id, &text, version).await
    })
    .await
}

#[tauri::command]
async fn lsp_change(
    state: State<'_, AppState>,
    uri: String,
    text: String,
    version: i64,
) -> Result<(), String> {
    with_lsp_client(&state, |client| async move {
        client.did_change(&uri, &text, version).await
    })
    .await
}

#[tauri::command]
async fn lsp_close(state: State<'_, AppState>, uri: String) -> Result<(), String> {
    with_lsp_client(&state, |client| async move { client.did_close(&uri).await }).await
}

#[tauri::command]
async fn lsp_complete(
    state: State<'_, AppState>,
    uri: String,
    line: u32,
    character: u32,
) -> Result<CompletionResultDto, String> {
    with_lsp_client(&state, |client| async move {
        client.completion(&uri, line, character).await
    })
    .await
}

// ---------------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------------

#[tauri::command]
async fn build_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    compiler_path: String,
    standard: String,
    warning_profile: String,
) -> Result<BuildResult, String> {
    let source = ensure_allowed(&state, &path)?;
    let cache = app_cache_dir(&app)?;
    let output_dir = cache.join("build");
    let compiler = PathBuf::from(compiler_path);
    let result = tokio::task::spawn_blocking(move || {
        build_source(&source, &compiler, &standard, &warning_profile, &output_dir)
    })
    .await
    .map_err(|e| format!("编译任务失败: {e}"))??;
    Ok(result)
}

// ---------------------------------------------------------------------------
// Run / PTY
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunStarted {
    run_id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PtyDataEvent {
    run_id: String,
    data: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PtyExitEvent {
    run_id: String,
    exit_code: Option<u32>,
}

fn kill_process_tree(pid: u32) {
    #[cfg(unix)]
    unsafe {
        // A negative pid addresses the process group created by the PTY. This is best-effort;
        // the child killer below covers platforms where the child is not a group leader.
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[tauri::command]
async fn run_program(
    app: AppHandle,
    state: State<'_, AppState>,
    program: String,
    cwd: String,
    compiler_path: Option<String>,
    run_id: Option<String>,
) -> Result<RunStarted, String> {
    let progress_app = app.clone();
    let cache = app_cache_dir(&app)?;
    let build_dir =
        fs::canonicalize(cache.join("build")).map_err(|e| format!("构建目录不存在: {e}"))?;
    let program_path = fs::canonicalize(&program).map_err(|e| format!("程序不存在: {e}"))?;
    if !program_path.starts_with(&build_dir) {
        return Err("只能运行本应用构建目录中的程序".into());
    }
    let cwd_path = {
        let guard = state.guard.lock().unwrap();
        guard.allowed_path(Path::new(&cwd))?
    };
    if !cwd_path.is_dir() {
        return Err("运行工作目录无效".into());
    }

    {
        let mut slot = state.run.lock().await;
        if let Some(old) = slot.take() {
            old.kill();
        }
    }

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("无法创建伪终端: {e}"))?;
    let mut cmd = CommandBuilder::new(&program_path);
    cmd.cwd(&cwd_path);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    if let Some(compiler) = compiler_path.as_ref().map(PathBuf::from) {
        if compiler.is_file() {
            for (key, value) in toolchain_child_env(&compiler) {
                cmd.env(key, value);
            }
        }
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("无法启动程序: {e}"))?;
    drop(pair.slave);
    let pid = child.process_id();
    let mut child = child;
    let killer = child.clone_killer();
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("无法读取终端输出: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("无法连接终端输入: {e}"))?;
    let master = pair.master;
    let run_id = run_id
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .unwrap_or_else(|| {
            format!(
                "run-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            )
        });

    // Stream output.
    let output_handle = app.clone();
    let output_run_id = run_id.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&buffer[..n]);
                    let _ = output_handle.emit(
                        "pty-data",
                        PtyDataEvent {
                            run_id: output_run_id.clone(),
                            data,
                        },
                    );
                }
                Err(_) => break,
            }
        }
    });

    // Wait for exit without holding a lock that would prevent run_stop from killing the child.
    let exit_handle = app.clone();
    let exit_run_id = run_id.clone();
    std::thread::spawn(move || loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let _ = exit_handle.emit(
                    "pty-exit",
                    PtyExitEvent {
                        run_id: exit_run_id,
                        exit_code: Some(status.exit_code()),
                    },
                );
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(_) => {
                let _ = exit_handle.emit(
                    "pty-exit",
                    PtyExitEvent {
                        run_id: exit_run_id,
                        exit_code: None,
                    },
                );
                break;
            }
        }
    });

    let run = ActiveRun {
        id: run_id.clone(),
        writer: Arc::new(StdMutex::new(writer)),
        master: Arc::new(StdMutex::new(master)),
        killer: Arc::new(StdMutex::new(killer)),
        pid,
    };
    *state.run.lock().await = Some(run);
    let _ = progress_app.emit(
        "run-started",
        RunStarted {
            run_id: run_id.clone(),
        },
    );
    Ok(RunStarted { run_id })
}

#[tauri::command]
async fn run_write(state: State<'_, AppState>, run_id: String, data: String) -> Result<(), String> {
    let slot = state.run.lock().await;
    let Some(run) = slot.as_ref().filter(|r| r.id == run_id) else {
        return Err("运行会话不存在或已经结束".into());
    };
    let mut writer = run.writer.lock().unwrap();
    writer
        .write_all(data.as_bytes())
        .map_err(|e| format!("写入程序输入失败: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("刷新程序输入失败: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn run_resize(
    state: State<'_, AppState>,
    run_id: String,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    let slot = state.run.lock().await;
    let Some(run) = slot.as_ref().filter(|r| r.id == run_id) else {
        return Err("运行会话不存在或已经结束".into());
    };
    let master = run.master.lock().unwrap();
    master
        .resize(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("调整终端大小失败: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn run_stop(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    let mut slot = state.run.lock().await;
    if let Some(run) = slot.as_ref().filter(|r| r.id == run_id) {
        run.kill();
        *slot = None;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// App bootstrap
// ---------------------------------------------------------------------------

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let state =
                AppState::new(&app.handle()).map_err(|e| Box::<dyn std::error::Error>::from(e))?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_platform_info,
            detect_compilers,
            validate_compiler,
            load_toolchain_dir,
            install_toolchain,
            cancel_install,
            install_clangd,
            detect_clangd,
            validate_clangd,
            grant_workspace,
            grant_file,
            list_dir,
            read_file,
            write_file,
            create_path,
            rename_path,
            delete_path,
            analyze_source,
            lsp_start,
            lsp_stop,
            lsp_open,
            lsp_change,
            lsp_close,
            lsp_complete,
            build_file,
            run_program,
            run_write,
            run_resize,
            run_stop,
        ])
        .run(tauri::generate_context!())
        .expect("error while running CppEditor");
}

/// Entry point used by the elevated helper when `--install-gcc-system` is passed.
pub fn run_elevated_gcc_install() -> i32 {
    #[cfg(target_os = "macos")]
    {
        eprintln!("macOS 不支持由本应用进行系统级 GCC 安装。");
        return 2;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let cache = std::env::temp_dir().join("cppeditor-system-install-cache");
        let cancel = AtomicBool::new(false);
        let result = install_gcc_system(&cache, &cancel, &move |progress| {
            eprintln!("[{}] {}", progress.stage, progress.message);
        });
        match result {
            Ok(compiler) => {
                println!("已安装 {}", compiler.label);
                0
            }
            Err(error) => {
                eprintln!("{error}");
                1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_sanitize_clamps_values() {
        let settings = Settings {
            standard: "c++23".into(),
            font_size: 100,
            ..Default::default()
        }
        .sanitize()
        .unwrap();
        assert_eq!(settings.font_size, 32);
        assert!(Settings {
            standard: "c++11".into(),
            ..Default::default()
        }
        .sanitize()
        .is_err());
    }
}
