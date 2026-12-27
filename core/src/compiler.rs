use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use walkdir::WalkDir;

use crate::model::{CompilerFamily, CompilerInfo, CompilerSource};

static VERSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\.(\d+)(?:\.(\d+))?").expect("valid version regex"));

const MAX_SCAN_FILES: usize = 20_000;
const MAX_SCAN_DEPTH: usize = 4;

/// Parse a compiler version from `g++ --version` / `clang++ --version` output.
pub fn parse_version_output(output: &str) -> Option<[u32; 3]> {
    let captures = VERSION_RE.captures(output)?;
    let major = captures.get(1)?.as_str().parse().ok()?;
    let minor = captures.get(2)?.as_str().parse().ok()?;
    let patch = captures
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    Some([major, minor, patch])
}

fn compiler_family(file_name: &str) -> Option<CompilerFamily> {
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("clang++") {
        Some(CompilerFamily::Clang)
    } else if lower.contains("g++") {
        Some(CompilerFamily::Gcc)
    } else {
        None
    }
}

fn compiler_names() -> Vec<String> {
    let mut names = vec!["g++".to_string(), "clang++".to_string()];
    for version in (6..=32).rev() {
        names.push(format!("g++-{version}"));
        names.push(format!("clang++-{version}"));
    }
    if cfg!(windows) {
        names = names.into_iter().map(|n| format!("{n}.exe")).collect();
    }
    names
}

fn is_candidate_file_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    stem.ends_with("g++")
        || stem.ends_with("clang++")
        || stem.contains("g++-")
        || stem.contains("clang++-")
}

fn executable_file(path: &Path, require_exec_bit: bool) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if require_exec_bit && meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    #[cfg(not(unix))]
    let _ = require_exec_bit;
    true
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn run_compiler(
    path: &Path,
    args: &[&str],
    current_dir: &Path,
) -> Result<std::process::Output, String> {
    Command::new(path)
        .args(args)
        .current_dir(current_dir)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("GCC_COLORS", "")
        .env("CLANG_FORCE_COLOR_DIAGNOSTICS", "0")
        .output()
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Run a real compile+link probe. A file merely called `g++` is not enough.
fn probe_compile(path: &Path) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| format!("无法创建探测目录: {e}"))?;
    let source = dir.path().join("probe.cpp");
    fs::write(
        &source,
        "#include <iostream>\n#include <string>\n#include <vector>\nint main(){std::vector<int> v{1,2}; std::cout << v[0]; return 0;}\n",
    )
    .map_err(|e| format!("无法写入探测源文件: {e}"))?;
    let output = dir
        .path()
        .join(if cfg!(windows) { "probe.exe" } else { "probe" });
    let result = run_compiler(
        path,
        &[
            source.to_string_lossy().as_ref(),
            "-o",
            output.to_string_lossy().as_ref(),
        ],
        dir.path(),
    )?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        return Err(format!(
            "编译探测失败: {}",
            stderr.lines().next().unwrap_or("未知错误")
        ));
    }
    if !output.exists() {
        return Err("编译探测未生成可执行文件".to_string());
    }
    Ok(())
}

/// Validate and describe a single candidate compiler.
pub fn probe_compiler(path: &Path, source: CompilerSource) -> Result<CompilerInfo, String> {
    let path = absolute(path);
    if !executable_file(&path, true) {
        return Err("文件不存在或不可执行".to_string());
    }
    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let family =
        compiler_family(file_name).ok_or_else(|| "文件名不是 g++ 或 clang++".to_string())?;
    let version_output = run_compiler(
        &path,
        &["--version"],
        path.parent().unwrap_or(Path::new(".")),
    )?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&version_output.stdout),
        String::from_utf8_lossy(&version_output.stderr)
    );
    if !version_output.status.success() {
        return Err("无法运行 --version".to_string());
    }
    let version_tuple =
        parse_version_output(&combined).ok_or_else(|| "无法解析编译器版本".to_string())?;
    probe_compile(&path)?;
    let version = format!(
        "{}.{}.{}",
        version_tuple[0], version_tuple[1], version_tuple[2]
    );
    let id = path.to_string_lossy().to_string();
    let name = file_name
        .strip_suffix(".exe")
        .unwrap_or(file_name)
        .to_string();
    Ok(CompilerInfo {
        id,
        path: path.to_string_lossy().to_string(),
        name,
        family,
        version: version.clone(),
        version_tuple,
        source,
        label: format!("{} {}", family.display_name(), version),
    })
}

fn scan_dir_for_names(dir: &Path, names: &[String], out: &mut Vec<PathBuf>) {
    for name in names {
        let candidate = dir.join(name);
        if executable_file(&candidate, true) {
            out.push(candidate);
        }
    }
}

fn system_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path));
    }
    #[cfg(target_os = "windows")]
    {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = env::var_os(var) {
                let root = PathBuf::from(root);
                dirs.push(root.join("LLVM").join("bin"));
                dirs.push(root.join("msys64").join("ucrt64").join("bin"));
                dirs.push(root.join("msys64").join("mingw64").join("bin"));
                dirs.push(root.join("msys64").join("clang64").join("bin"));
                dirs.push(root.join("Microsoft").join("WinGet").join("Links"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/opt/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/usr/bin"));
        dirs.push(PathBuf::from("/opt/cppeditor/toolchains"));
    }
    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

#[cfg(target_os = "macos")]
fn macos_command_line_tools_present() -> bool {
    Command::new("xcode-select")
        .arg("-p")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn macos_filter_stub(dir: &Path) -> bool {
    dir == Path::new("/usr/bin") && !macos_command_line_tools_present()
}

#[cfg(not(target_os = "macos"))]
fn macos_filter_stub(_dir: &Path) -> bool {
    false
}

fn collect_system_candidates() -> Vec<(PathBuf, CompilerSource)> {
    let names = compiler_names();
    let mut out = Vec::new();
    for dir in system_search_dirs() {
        if macos_filter_stub(&dir) {
            // Avoid invoking the /usr/bin/clang++ stub on a machine without Command Line Tools:
            // doing so pops up an OS installer dialog.
            scan_dir_for_names(
                &dir,
                &[
                    "g++".to_string(),
                    "g++.exe".to_string(),
                    "clang++".to_string(),
                    "clang++.exe".to_string(),
                ],
                &mut out,
            );
            continue;
        }
        scan_dir_for_names(&dir, &names, &mut out);
    }
    out.into_iter()
        .map(|p| (p, CompilerSource::System))
        .collect()
}

fn scan_root_for_candidates(root: &Path, source: CompilerSource) -> Vec<(PathBuf, CompilerSource)> {
    if !root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut visited = 0usize;
    for entry in WalkDir::new(root)
        .max_depth(MAX_SCAN_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "node_modules" | "target" | "__pycache__"
            )
        })
        .flatten()
    {
        visited += 1;
        if visited > MAX_SCAN_FILES {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if !is_candidate_file_name(&name) {
            continue;
        }
        if executable_file(entry.path(), true) {
            out.push((entry.into_path(), source));
        }
    }
    out
}

/// List valid compilers in an arbitrary directory (the "load directory" flow).
pub fn find_compilers_in_dir(dir: &Path) -> Vec<CompilerInfo> {
    find_compilers_in_dir_with_source(dir, CompilerSource::Loaded)
}

/// Find valid compilers below a directory and tag them with the caller's source.
pub fn find_compilers_in_dir_with_source(dir: &Path, source: CompilerSource) -> Vec<CompilerInfo> {
    let root = absolute(dir);
    let candidates = scan_root_for_candidates(&root, source);
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for (path, source) in candidates {
        let canon = canonical(&path);
        if !seen.insert(canon) {
            continue;
        }
        if let Ok(info) = probe_compiler(&path, source) {
            result.push(info);
        }
    }
    rank_compilers(&mut result);
    result
}

fn source_rank(source: CompilerSource) -> u8 {
    match source {
        CompilerSource::System => 0,
        CompilerSource::SystemManaged => 1,
        CompilerSource::Local => 2,
        CompilerSource::Loaded => 3,
    }
}

fn family_rank(family: CompilerFamily) -> u8 {
    match family {
        CompilerFamily::Gcc => 0,
        CompilerFamily::Clang => 1,
    }
}

pub fn rank_compilers(compilers: &mut [CompilerInfo]) {
    compilers.sort_by(|a, b| {
        source_rank(a.source)
            .cmp(&source_rank(b.source))
            .then(family_rank(a.family).cmp(&family_rank(b.family)))
            .then(b.version_tuple.cmp(&a.version_tuple))
            .then(a.path.cmp(&b.path))
    });
}

/// Detect system, app-managed and explicitly loaded compilers. Every candidate is compile-probed.
pub fn detect_compilers(
    local_roots: &[PathBuf],
    system_managed_roots: &[PathBuf],
    loaded_executables: &[PathBuf],
) -> Vec<CompilerInfo> {
    let mut candidates: Vec<(PathBuf, CompilerSource)> = collect_system_candidates();
    for root in local_roots {
        candidates.extend(scan_root_for_candidates(root, CompilerSource::Local));
    }
    for root in system_managed_roots {
        candidates.extend(scan_root_for_candidates(
            root,
            CompilerSource::SystemManaged,
        ));
    }
    for executable in loaded_executables {
        if executable_file(executable, true) {
            candidates.push((executable.clone(), CompilerSource::Loaded));
        }
    }

    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for (path, source) in candidates {
        let canon = canonical(&path);
        if !seen.insert(canon) {
            continue;
        }
        if let Ok(info) = probe_compiler(&path, source) {
            result.push(info);
        }
    }
    rank_compilers(&mut result);
    result
}

/// Automatic selection policy: explicit valid choice, then system compilers, then local,
/// then loaded directories. Within one source, GCC is preferred over Clang and newer versions
/// win within a family.
pub fn pick_default_compiler(
    compilers: &[CompilerInfo],
    explicit_path: Option<&str>,
) -> Option<CompilerInfo> {
    if let Some(path) = explicit_path {
        if let Some(found) = compilers.iter().find(|c| c.path == path) {
            return Some(found.clone());
        }
    }
    let mut sorted = compilers.to_vec();
    rank_compilers(&mut sorted);
    sorted.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gcc_version() {
        assert_eq!(
            parse_version_output("g++ (GCC) 16.2.1 20260810\nCopyright..."),
            Some([16, 2, 1])
        );
    }

    #[test]
    fn parses_clang_version() {
        assert_eq!(
            parse_version_output(
                "Ubuntu clang version 18.1.3 (1ubuntu1)\nTarget: x86_64-pc-linux-gnu"
            ),
            Some([18, 1, 3])
        );
    }

    #[test]
    fn rejects_non_compiler_names() {
        assert_eq!(compiler_family("cc"), None);
        assert_eq!(compiler_family("clangd"), None);
        assert_eq!(
            compiler_family("x86_64-conda-linux-gnu-g++"),
            Some(CompilerFamily::Gcc)
        );
        assert_eq!(compiler_family("clang++-18"), Some(CompilerFamily::Clang));
    }

    #[test]
    fn ranks_system_gcc_before_system_clang() {
        let mk = |name: &str, path: &str, family, source, version| CompilerInfo {
            id: path.to_string(),
            path: path.to_string(),
            name: name.to_string(),
            family,
            version: "0.0.0".into(),
            version_tuple: version,
            source,
            label: String::new(),
        };
        let clang = mk(
            "clang++",
            "/usr/bin/clang++",
            CompilerFamily::Clang,
            CompilerSource::System,
            [18, 0, 0],
        );
        let gcc = mk(
            "g++",
            "/usr/bin/g++",
            CompilerFamily::Gcc,
            CompilerSource::System,
            [13, 0, 0],
        );
        let local = mk(
            "g++",
            "/home/u/.local/g++",
            CompilerFamily::Gcc,
            CompilerSource::Local,
            [16, 2, 0],
        );
        let mut list = vec![local.clone(), clang.clone(), gcc.clone()];
        rank_compilers(&mut list);
        assert_eq!(list[0].path, "/usr/bin/g++");
        assert_eq!(list[1].path, "/usr/bin/clang++");
        assert_eq!(list[2].path, "/home/u/.local/g++");
        assert_eq!(
            pick_default_compiler(&list, None).unwrap().path,
            "/usr/bin/g++"
        );
        assert_eq!(
            pick_default_compiler(&list, Some("/home/u/.local/g++"))
                .unwrap()
                .path,
            "/home/u/.local/g++"
        );
    }

    #[test]
    fn probes_install_directory_when_requested() {
        let exe = if cfg!(windows) { "g++.exe" } else { "g++" };
        if let Some(path) = env::var_os("PATH").and_then(|p| {
            env::split_paths(&p)
                .map(|d| d.join(exe))
                .find(|p| p.is_file())
        }) {
            let dir = path.parent().unwrap();
            let found = find_compilers_in_dir(dir);
            assert!(
                found.iter().any(|c| c.path.ends_with(exe)),
                "expected {exe} in {dir:?}"
            );
        }
    }
}
