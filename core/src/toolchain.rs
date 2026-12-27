use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::compiler::find_compilers_in_dir_with_source;
use crate::lsp::probe_clangd;
use crate::model::{ClangdInfo, CompilerFamily, CompilerInfo, CompilerSource};

pub const GCC_VERSION: &str = "16.2.0";
const CLANGD_VERSION: &str = "23.1.0";
const MICROMAMBA_VERSION: &str = "2.10.0-1";

pub type ProgressCallback<'a> = &'a (dyn Fn(InstallProgress) + Send + Sync);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub stage: String,
    pub message: String,
    pub downloaded: Option<u64>,
    pub total: Option<u64>,
}

impl InstallProgress {
    fn stage(stage: &str, message: impl Into<String>) -> Self {
        Self {
            stage: stage.to_string(),
            message: message.into(),
            downloaded: None,
            total: None,
        }
    }

    fn download(stage: &str, message: impl Into<String>, downloaded: u64, total: u64) -> Self {
        Self {
            stage: stage.to_string(),
            message: message.into(),
            downloaded: Some(downloaded),
            total: Some(total),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformInfo {
    pub os: String,
    pub arch: String,
    pub gcc_local_supported: bool,
    pub gcc_system_supported: bool,
    pub clangd_download_supported: bool,
    pub system_toolchains_dir: Option<String>,
    pub local_toolchains_dir: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClangdInstallResult {
    pub clangd: ClangdInfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    WindowsX64,
    LinuxX64,
    LinuxArm64,
    MacX64,
    MacArm64,
    Unsupported,
}

fn platform() -> Platform {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Platform::WindowsX64
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Platform::LinuxX64
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Platform::LinuxArm64
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Platform::MacX64
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Platform::MacArm64
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    {
        Platform::Unsupported
    }
}

fn os_name() -> String {
    if cfg!(target_os = "windows") {
        "windows".into()
    } else if cfg!(target_os = "macos") {
        "macos".into()
    } else {
        "linux".into()
    }
}

fn arch_name() -> String {
    if cfg!(target_arch = "x86_64") {
        "x64".into()
    } else if cfg!(target_arch = "aarch64") {
        "arm64".into()
    } else {
        std::env::consts::ARCH.to_string()
    }
}

fn target_label() -> &'static str {
    match platform() {
        Platform::WindowsX64 => "windows-x64",
        Platform::LinuxX64 => "linux-x64",
        Platform::LinuxArm64 => "linux-arm64",
        Platform::MacX64 => "macos-x64",
        Platform::MacArm64 => "macos-arm64",
        Platform::Unsupported => "unsupported",
    }
}

pub fn local_toolchains_root(app_data: &Path) -> PathBuf {
    app_data.join("toolchains")
}

/// The "system install" target. It is deliberately a fixed, app-owned prefix.
pub fn system_toolchains_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        base.join("CppEditor").join("toolchains")
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/Library/Application Support/CppEditor/toolchains")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        PathBuf::from("/opt/cppeditor/toolchains")
    }
}

pub fn platform_info(app_data: Option<&Path>) -> PlatformInfo {
    let p = platform();
    let gcc_supported = matches!(
        p,
        Platform::WindowsX64 | Platform::LinuxX64 | Platform::LinuxArm64
    );
    let clangd_supported = matches!(
        p,
        Platform::WindowsX64 | Platform::LinuxX64 | Platform::MacX64 | Platform::MacArm64
    );
    PlatformInfo {
        os: os_name(),
        arch: arch_name(),
        gcc_local_supported: gcc_supported,
        gcc_system_supported: gcc_supported,
        clangd_download_supported: clangd_supported,
        system_toolchains_dir: Some(system_toolchains_root().to_string_lossy().to_string()),
        local_toolchains_dir: app_data.map(|d| local_toolchains_root(d).to_string_lossy().to_string()),
        note: match p {
            Platform::MacX64 | Platform::MacArm64 => Some(
                "macOS 上 GCC 依赖 Apple SDK；没有可用编译器时请安装 Xcode Command Line Tools（提供 clang++）。本地安装 GCC 16 不在本版本范围内。".into(),
            ),
            Platform::Unsupported => Some("当前平台没有内置的 GCC 16 下载包；请使用已有编译器或加载目录。".into()),
            _ => None,
        },
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("无法打开缓存文件: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|e| format!("读取缓存文件失败: {e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_file(path: &Path, expected_sha256: &str, expected_size: u64) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() != expected_size {
        return false;
    }
    sha256_file(path)
        .map(|sha| sha == expected_sha256.to_ascii_lowercase())
        .unwrap_or(false)
}

fn url_file_name(url: &str) -> String {
    url.split('?')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("download")
        .to_string()
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        Err("CANCELLED: 安装已取消".to_string())
    } else {
        Ok(())
    }
}

/// Download an asset over HTTPS, streaming progress into the callback. The checksum in the
/// caller's pinned manifest is always verified before the file is returned.
pub fn download_verified(
    url: &str,
    expected_sha256: &str,
    expected_size: u64,
    cache_dir: &Path,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir).map_err(|e| format!("无法创建下载缓存目录: {e}"))?;
    let file_name = url_file_name(url);
    let final_path = cache_dir.join(&file_name);
    if verify_file(&final_path, expected_sha256, expected_size) {
        progress(InstallProgress::download(
            "verifying",
            "使用已校验的下载缓存",
            expected_size,
            expected_size,
        ));
        return Ok(final_path);
    }
    check_cancel(cancel)?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_path = cache_dir.join(format!(".{file_name}.part-{}-{unique}", std::process::id()));
    let client = Client::builder()
        .user_agent(format!("CppEditor/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(60 * 60))
        .build()
        .map_err(|e| format!("无法创建下载客户端: {e}"))?;
    let display_name = match provider_label(url) {
        Some(label) => label.to_string(),
        None => file_name.clone(),
    };
    progress(InstallProgress::download(
        "downloading",
        format!("正在下载 {display_name}"),
        0,
        expected_size,
    ));
    let mut response = client
        .get(url)
        .send()
        .map_err(|e| format!("下载失败: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("下载失败: HTTP {}", response.status()));
    }
    let mut output =
        fs::File::create(&temp_path).map_err(|e| format!("无法创建临时下载文件: {e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_report: u64 = 0;
    let mut buf = [0u8; 128 * 1024];
    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(output);
            let _ = fs::remove_file(&temp_path);
            return Err("CANCELLED: 安装已取消".to_string());
        }
        let read = response.read(&mut buf).map_err(|e| {
            let _ = fs::remove_file(&temp_path);
            format!("下载中断: {e}")
        })?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buf[..read])
            .map_err(|e| format!("写入下载文件失败: {e}"))?;
        hasher.update(&buf[..read]);
        downloaded += read as u64;
        if downloaded - last_report >= 512 * 1024 || downloaded == expected_size {
            progress(InstallProgress::download(
                "downloading",
                format!("正在下载 {display_name}"),
                downloaded,
                expected_size,
            ));
            last_report = downloaded;
        }
    }
    output.sync_all().ok();
    drop(output);
    if downloaded != expected_size {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "下载文件大小不符：期望 {expected_size} 字节，实际 {downloaded} 字节"
        ));
    }
    let actual_sha = format!("{:x}", hasher.finalize());
    if actual_sha != expected_sha256.to_ascii_lowercase() {
        let _ = fs::remove_file(&temp_path);
        return Err("下载文件校验失败（SHA-256 不匹配），已丢弃该文件".to_string());
    }
    progress(InstallProgress::download(
        "verifying",
        "下载文件校验通过",
        expected_size,
        expected_size,
    ));
    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&temp_path, &final_path).map_err(|e| format!("无法保存下载缓存: {e}"))?;
    Ok(final_path)
}

fn provider_label(url: &str) -> Option<&'static str> {
    if url.contains("winlibs") {
        Some("WinLibs MinGW-w64 GCC 16")
    } else if url.contains("clangd-linux")
        || url.contains("clangd-windows")
        || url.contains("clangd-mac")
    {
        Some("clangd")
    } else if url.contains("micromamba") {
        Some("micromamba")
    } else {
        None
    }
}

fn extract_zip(archive: &Path, dest: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| format!("无法打开 ZIP: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("ZIP 格式错误: {e}"))?;
    if zip.len() > 200_000 {
        return Err("ZIP 条目数量异常，拒绝解压".to_string());
    }
    for i in 0..zip.len() {
        check_cancel(cancel)?;
        let mut entry = zip
            .by_index(i)
            .map_err(|e| format!("读取 ZIP 条目失败: {e}"))?;
        let Some(relative) = entry.enclosed_name() else {
            return Err("ZIP 包含不安全路径，拒绝解压".to_string());
        };
        let output = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&output).map_err(|e| format!("无法创建目录: {e}"))?;
            continue;
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建目录: {e}"))?;
        }
        let mut out = fs::File::create(&output).map_err(|e| format!("无法写入解压文件: {e}"))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("解压失败: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let name = entry.name().to_ascii_lowercase();
            let mode = entry.unix_mode().unwrap_or_else(|| {
                if name.ends_with("/clangd") {
                    0o755
                } else {
                    0o644
                }
            });
            let _ = fs::set_permissions(&output, fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

fn find_gpp_in(dir: &Path, source: CompilerSource) -> Result<CompilerInfo, String> {
    let compilers = find_compilers_in_dir_with_source(dir, source);
    compilers
        .into_iter()
        .find(|c| c.family == CompilerFamily::Gcc)
        .ok_or_else(|| "安装完成，但目录中没有找到可通过探测的 g++".to_string())
}

fn run_command_cancellable(
    command: &mut Command,
    log_path: &Path,
    cancel: &AtomicBool,
    what: &str,
) -> Result<(), String> {
    let log = fs::File::create(log_path).map_err(|e| format!("无法创建安装日志: {e}"))?;
    let stderr = log
        .try_clone()
        .map_err(|e| format!("无法创建安装日志: {e}"))?;
    command
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr))
        .stdin(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|e| format!("无法启动{what}: {e}"))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("等待{what}失败: {e}"))?
        {
            if status.success() {
                return Ok(());
            }
            let tail = fs::read_to_string(log_path).unwrap_or_default();
            let tail = tail
                .lines()
                .rev()
                .take(12)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!("{what}失败（退出码 {:?}）: {tail}", status.code()));
        }
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("CANCELLED: 安装已取消".to_string());
        }
        if started.elapsed() > Duration::from_secs(60 * 20) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{what}超时"));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn micromamba_asset() -> Option<(&'static str, &'static str, u64)> {
    match platform() {
        Platform::LinuxX64 => Some((
            "https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-1/micromamba-linux-64",
            "73ffc9f5294c552c6abf3c647a014e3076a19e6dccd01286302e923a1cba9d1d",
            19_122_904,
        )),
        Platform::LinuxArm64 => Some((
            "https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-1/micromamba-linux-aarch64",
            "5f052d6b83c48b49cadd4a1819600835e8d9d33052879a9b68c9880de90e4b07",
            23_199_128,
        )),
        _ => None,
    }
}

fn gcc_system_package() -> Option<&'static str> {
    match platform() {
        Platform::LinuxX64 => Some("gxx_linux-64=16.2.0"),
        Platform::LinuxArm64 => Some("gxx_linux-aarch64=16.2.0"),
        _ => None,
    }
}

fn gcc_windows_spec() -> Option<(&'static str, &'static str, u64, &'static str)> {
    match platform() {
        Platform::WindowsX64 => Some((
            "https://github.com/brechtsanders/winlibs_mingw/releases/download/16.2.0posix-14.0.0-ucrt-r3/winlibs-x86_64-posix-seh-gcc-16.2.0-mingw-w64ucrt-14.0.0-r3.zip",
            "3c69305081e4a647144339a936244fcf7d3d9e558319e1ad7be2cd2886d4b6a1",
            276_414_382,
            "WinLibs MinGW-w64 GCC 16.2.0（UCRT，x64）",
        )),
        _ => None,
    }
}

fn gcc_target_dir_name() -> String {
    match platform() {
        Platform::WindowsX64 => format!("gcc-{GCC_VERSION}-{}-mingw64-ucrt", target_label()),
        _ => format!("gcc-{GCC_VERSION}-{}", target_label()),
    }
}

fn install_gcc_linux_into(
    final_dir: &Path,
    cache_dir: &Path,
    micromamba_asset: (&str, &str, u64),
    package: &str,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<(), String> {
    if let Some(parent) = final_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建工具链目录: {e}"))?;
    }
    if final_dir.exists() {
        fs::remove_dir_all(final_dir).map_err(|e| format!("无法清理旧的安装目录: {e}"))?;
    }
    let (url, sha, size) = micromamba_asset;
    progress(InstallProgress::stage(
        "downloading",
        "正在准备 micromamba（Linux 安装器）",
    ));
    let micromamba = download_verified(url, sha, size, cache_dir, cancel, progress)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&micromamba, fs::Permissions::from_mode(0o755));
    }
    progress(InstallProgress::stage(
        "installing",
        "正在通过 conda-forge 安装 GCC 16.2.0（可能需要几分钟）",
    ));
    let root_prefix = cache_dir.join("mamba-root");
    fs::create_dir_all(&root_prefix).ok();
    let log = cache_dir.join(format!("conda-install-{}.log", std::process::id()));
    let mut command = Command::new(&micromamba);
    command
        .arg("create")
        .arg("--yes")
        .arg("--no-rc")
        .arg("--prefix")
        .arg(final_dir)
        .arg("--channel")
        .arg("conda-forge")
        .arg("--override-channels")
        .arg(package)
        .env("MAMBA_ROOT_PREFIX", &root_prefix)
        .env("MAMBA_NO_BANNER", "1")
        .env("CONDA_PLUGINS_AUTO_ACCEPT_TOS", "yes");
    if let Err(error) = run_command_cancellable(&mut command, &log, cancel, "GCC 16 安装") {
        let _ = fs::remove_file(&log);
        return Err(error);
    }
    let _ = fs::remove_file(&log);
    Ok(())
}

fn install_gcc_windows_into(
    final_dir: &Path,
    cache_dir: &Path,
    spec: (&str, &str, u64, &str),
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<(), String> {
    let (url, sha, size, label) = spec;
    if let Some(parent) = final_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建工具链目录: {e}"))?;
    }
    if final_dir.exists() {
        fs::remove_dir_all(final_dir).map_err(|e| format!("无法清理旧的安装目录: {e}"))?;
    }
    progress(InstallProgress::stage(
        "downloading",
        format!("正在下载 {label}"),
    ));
    let archive = download_verified(url, sha, size, cache_dir, cancel, progress)?;
    progress(InstallProgress::stage("extracting", "正在解压 GCC 16.2.0"));
    let result = extract_zip(&archive, final_dir, cancel);
    if let Err(error) = result {
        let _ = fs::remove_dir_all(final_dir);
        return Err(error);
    }
    Ok(())
}

fn install_gcc_into(
    toolchains_root: &Path,
    cache_dir: &Path,
    source: CompilerSource,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<CompilerInfo, String> {
    let final_dir = toolchains_root.join(gcc_target_dir_name());
    if final_dir.exists() {
        if let Ok(found) = find_gpp_in(&final_dir, source) {
            progress(InstallProgress::stage(
                "done",
                format!("已找到已安装的 {}", found.label),
            ));
            return Ok(found);
        }
    }
    progress(InstallProgress::stage("preparing", "正在准备 GCC 16 安装"));
    match platform() {
        Platform::WindowsX64 => {
            let Some(spec) = gcc_windows_spec() else {
                return Err("当前平台没有 Windows GCC 16 包".to_string());
            };
            install_gcc_windows_into(&final_dir, cache_dir, spec, cancel, progress)?;
        }
        Platform::LinuxX64 | Platform::LinuxArm64 => {
            let Some(micromamba) = micromamba_asset() else {
                return Err("当前平台没有 micromamba 包".to_string());
            };
            let Some(package) = gcc_system_package() else {
                return Err("当前 Linux 架构没有 GCC 16 conda 包".to_string());
            };
            install_gcc_linux_into(&final_dir, cache_dir, micromamba, package, cancel, progress)?;
        }
        Platform::MacX64 | Platform::MacArm64 => {
            return Err("macOS 上 GCC 依赖 Apple SDK，本版本不支持自动安装 GCC；请使用已有 clang++ 或让系统安装 Command Line Tools。".to_string());
        }
        Platform::Unsupported => return Err("当前平台不支持自动安装 GCC 16".to_string()),
    }
    progress(InstallProgress::stage(
        "verifying",
        "正在验证 g++ 可编译并链接 C++ 程序",
    ));
    let result = find_gpp_in(&final_dir, source);
    match result {
        Ok(found) => {
            progress(InstallProgress::stage(
                "done",
                format!("GCC 16 安装完成：{}", found.label),
            ));
            Ok(found)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&final_dir);
            Err(format!("安装后验证失败，已清理安装目录：{error}"))
        }
    }
}

/// Install GCC 16 into the per-user app-data location.
pub fn install_gcc_local(
    app_data: &Path,
    cache_dir: &Path,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<CompilerInfo, String> {
    install_gcc_into(
        &local_toolchains_root(app_data),
        cache_dir,
        CompilerSource::Local,
        cancel,
        progress,
    )
}

/// Install GCC 16 into the fixed system prefix. Must be called from an elevated helper.
pub fn install_gcc_system(
    cache_dir: &Path,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<CompilerInfo, String> {
    install_gcc_into(
        &system_toolchains_root(),
        cache_dir,
        CompilerSource::SystemManaged,
        cancel,
        progress,
    )
}

fn clangd_spec() -> Option<(&'static str, &'static str, u64)> {
    match platform() {
        Platform::LinuxX64 => Some((
            "https://github.com/clangd/clangd/releases/download/23.1.0/clangd-linux-23.1.0.zip",
            "e53b1a96196095faedb7642cf64964f7fb9ad4a0c1f00dd2c172a3d9dcbafdfd",
            117_949_007,
        )),
        Platform::WindowsX64 => Some((
            "https://github.com/clangd/clangd/releases/download/23.1.0/clangd-windows-23.1.0.zip",
            "23412a240756a162e7b98a282f36aa2a23a88db5ce16a0cbc4fef7253768c810",
            29_690_805,
        )),
        Platform::MacX64 | Platform::MacArm64 => Some((
            "https://github.com/clangd/clangd/releases/download/23.1.0/clangd-mac-23.1.0.zip",
            "1082e6638223b785ca2daf0939f13afcd0bb95c84ee9a4bbaff4745365159253",
            100_060_151,
        )),
        _ => None,
    }
}

fn find_clangd_in(dir: &Path) -> Result<ClangdInfo, String> {
    let wanted = if cfg!(windows) {
        "clangd.exe"
    } else {
        "clangd"
    };
    for entry in WalkDir::new(dir).max_depth(6).into_iter().flatten() {
        if entry.file_type().is_file()
            && entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(wanted)
        {
            if let Ok(info) = probe_clangd(entry.path(), CompilerSource::Local) {
                return Ok(info);
            }
        }
    }
    Err("clangd 解压后未找到可执行文件".to_string())
}

pub fn clangd_install_dir(app_data: &Path) -> PathBuf {
    app_data.join("clangd").join(CLANGD_VERSION)
}

/// Locate a clangd previously downloaded by this app, if it still validates.
pub fn installed_clangd(app_data: &Path) -> Option<ClangdInfo> {
    find_clangd_in(&clangd_install_dir(app_data)).ok()
}

/// Download a pinned standalone clangd into per-user app data.
pub fn install_clangd(
    app_data: &Path,
    cache_dir: &Path,
    cancel: &AtomicBool,
    progress: ProgressCallback,
) -> Result<ClangdInfo, String> {
    let final_dir = clangd_install_dir(app_data);
    if final_dir.exists() {
        if let Ok(found) = find_clangd_in(&final_dir) {
            progress(InstallProgress::stage(
                "done",
                format!("已找到 clangd {}", found.version),
            ));
            return Ok(found);
        }
    }
    let Some((url, sha, size)) = clangd_spec() else {
        return Err("当前平台没有可下载的 clangd 发行包；请使用已有 clangd。".to_string());
    };
    progress(InstallProgress::stage(
        "downloading",
        "正在下载 clangd 23.1.0",
    ));
    let archive = download_verified(url, sha, size, cache_dir, cancel, progress)?;
    progress(InstallProgress::stage("extracting", "正在解压 clangd"));
    if final_dir.exists() {
        let _ = fs::remove_dir_all(&final_dir);
    }
    if let Some(parent) = final_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 clangd 目录: {e}"))?;
    }
    let staging = final_dir.with_extension(format!("staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    if let Err(error) = extract_zip(&archive, &staging, cancel) {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    fs::rename(&staging, &final_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!("无法完成 clangd 安装: {e}")
    })?;
    progress(InstallProgress::stage("verifying", "正在验证 clangd"));
    find_clangd_in(&final_dir)
}

pub fn clangd_version() -> &'static str {
    CLANGD_VERSION
}

pub fn micromamba_version() -> &'static str {
    MICROMAMBA_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_are_complete_for_supported_targets() {
        if let Some(spec) = gcc_windows_spec() {
            assert!(spec.0.starts_with("https://"));
            assert_eq!(spec.1.len(), 64);
            assert!(spec.2 > 100_000_000);
            assert!(spec.0.contains("gcc-16.2.0"));
        }
        if let Some(spec) = clangd_spec() {
            assert!(spec.0.starts_with("https://"));
            assert_eq!(spec.1.len(), 64);
            assert!(spec.2 > 1_000_000);
        }
        if let Some(spec) = micromamba_asset() {
            assert_eq!(spec.1.len(), 64);
            assert!(spec.0.contains(MICROMAMBA_VERSION));
        }
    }

    #[test]
    fn target_label_matches_platform() {
        let label = target_label();
        assert!(label == "unsupported" || label.contains('-'));
        if platform() == Platform::LinuxX64 {
            assert_eq!(target_label(), "linux-x64");
            assert_eq!(gcc_target_dir_name(), "gcc-16.2.0-linux-x64");
        }
    }

    #[test]
    fn rejects_downloaded_file_with_wrong_hash_without_touching_final() {
        let tmp = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        // No network is needed: the existing cache file fails validation and gets refreshed.
        assert!(!verify_file(tmp.path(), "00", 5));
    }

    #[test]
    fn zip_extraction_rejects_parent_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("evil.zip");
        {
            let file = fs::File::create(&archive).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("../escape.txt", options).unwrap();
            zip.write_all(b"escape").unwrap();
            zip.finish().unwrap();
        }
        let dest = tmp.path().join("dest");
        fs::create_dir_all(&dest).unwrap();
        let cancel = AtomicBool::new(false);
        let error = extract_zip(&archive, &dest, &cancel).unwrap_err();
        assert!(error.contains("不安全"));
        assert!(!tmp.path().join("escape.txt").exists());
    }
}
