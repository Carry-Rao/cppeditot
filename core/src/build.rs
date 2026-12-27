use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::diagnostics::parse_compiler_diagnostics;
use crate::model::Diagnostic;
use crate::util::{strip_ansi, truncate_output};

const MAX_COMPILER_OUTPUT: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub diagnostics: Vec<Diagnostic>,
    pub binary: Option<String>,
    pub duration_ms: u64,
    pub command: Vec<String>,
}

pub fn standard_flag(standard: &str) -> Result<&'static str, String> {
    match standard {
        "c++17" => Ok("-std=c++17"),
        "c++20" => Ok("-std=c++20"),
        "c++23" => Ok("-std=c++23"),
        "c++26" => Ok("-std=c++26"),
        _ => Err(format!("不支持的 C++ 标准: {standard}")),
    }
}

pub fn warning_flags(profile: &str) -> Vec<&'static str> {
    match profile {
        "strict" => vec![
            "-Wall",
            "-Wextra",
            "-Wshadow",
            "-Wconversion",
            "-Wsign-conversion",
            "-Wpedantic",
        ],
        _ => vec!["-Wall", "-Wextra"],
    }
}

fn is_cpp_source(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("cpp") | Some("cc") | Some("cxx")
    )
}

fn binary_name(source: &Path) -> String {
    let canonical = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("program");
    let safe_stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    format!("{safe_stem}-{}{}", &digest[..12], suffix)
}

/// Paths whose environment variables help a managed compiler find its own runtime libraries.
pub fn compiler_runtime_dirs(compiler: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(bin) = compiler.parent() {
        dirs.push(bin.to_path_buf());
        if let Some(prefix) = bin.parent() {
            for name in ["lib", "lib64", "lib64/gcc", "mingw64/lib"] {
                let candidate = prefix.join(name);
                if candidate.is_dir() {
                    dirs.push(candidate);
                }
            }
        }
    }
    dirs
}

/// Environment additions for compile/run children. Never modifies global environment.
pub fn toolchain_child_env(compiler: &Path) -> Vec<(OsString, OsString)> {
    let mut envs = Vec::new();
    let dirs = compiler_runtime_dirs(compiler);
    let Some(bin) = compiler.parent() else {
        return envs;
    };
    let path_key = if cfg!(windows) { "PATH" } else { "PATH" };
    let existing_path = std::env::var_os(path_key).unwrap_or_default();
    let mut paths: Vec<PathBuf> = dirs.iter().cloned().collect();
    paths.extend(std::env::split_paths(&existing_path));
    if let Ok(joined) = std::env::join_paths(paths) {
        envs.push((OsString::from(path_key), joined));
    }
    #[cfg(target_os = "macos")]
    {
        let lib_dirs: Vec<PathBuf> = dirs
            .into_iter()
            .filter(|d| d.file_name().and_then(|n| n.to_str()) != Some("bin"))
            .collect();
        if !lib_dirs.is_empty() {
            let existing = std::env::var_os("DYLD_LIBRARY_PATH").unwrap_or_default();
            let mut all: Vec<PathBuf> = lib_dirs.into_iter().collect();
            all.extend(std::env::split_paths(&existing));
            if let Ok(joined) = std::env::join_paths(all) {
                envs.push((OsString::from("DYLD_LIBRARY_PATH"), joined.clone()));
                envs.push((OsString::from("DYLD_FALLBACK_LIBRARY_PATH"), joined));
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let lib_dirs: Vec<PathBuf> = dirs
            .into_iter()
            .filter(|d| d.file_name().and_then(|n| n.to_str()) != Some("bin"))
            .collect();
        if !lib_dirs.is_empty() {
            let existing = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
            let mut all: Vec<PathBuf> = lib_dirs.into_iter().collect();
            all.extend(std::env::split_paths(&existing));
            if let Ok(joined) = std::env::join_paths(all) {
                envs.push((OsString::from("LD_LIBRARY_PATH"), joined));
            }
        }
    }
    let _ = bin;
    envs
}

/// Compile one translation unit. This is synchronous and uses the same file content that is on disk.
pub fn build_source(
    source: &Path,
    compiler: &Path,
    standard: &str,
    warning_profile: &str,
    output_dir: &Path,
) -> Result<BuildResult, String> {
    if !source.is_file() {
        return Err("源文件不存在".to_string());
    }
    if !is_cpp_source(source) {
        return Err("只能编译 .cpp、.cc 或 .cxx 文件".to_string());
    }
    if !compiler.is_file() {
        return Err("所选编译器不存在或不可执行".to_string());
    }
    let std_flag = standard_flag(standard)?;
    fs::create_dir_all(output_dir).map_err(|e| format!("无法创建构建目录: {e}"))?;
    let source = fs::canonicalize(source).map_err(|e| format!("无法解析源文件路径: {e}"))?;
    let working_dir = source.parent().unwrap_or(Path::new(".")).to_path_buf();
    let binary = output_dir.join(binary_name(&source));
    let _ = fs::remove_file(&binary);

    let mut args: Vec<String> = vec![std_flag.to_string()];
    args.extend(
        warning_flags(warning_profile)
            .into_iter()
            .map(|s| s.to_string()),
    );
    args.extend([
        "-O0".to_string(),
        "-g".to_string(),
        source.to_string_lossy().to_string(),
        "-o".to_string(),
        binary.to_string_lossy().to_string(),
    ]);

    let started = Instant::now();
    let mut command = Command::new(compiler);
    command.args(&args).current_dir(&working_dir);
    command
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("GCC_COLORS", "")
        .env("CLANG_FORCE_COLOR_DIAGNOSTICS", "0");
    for (key, value) in toolchain_child_env(compiler) {
        command.env(key, value);
    }
    let output = command
        .output()
        .map_err(|e| format!("无法启动编译器 {}: {e}", compiler.display()))?;
    let duration_ms = started.elapsed().as_millis() as u64;
    let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.stderr.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    let clean = strip_ansi(&combined);
    let success = output.status.success() && binary.is_file();
    let diagnostics = parse_compiler_diagnostics(&clean, &working_dir, None);
    let mut command_line = vec![compiler.to_string_lossy().to_string()];
    command_line.extend(args.iter().cloned());

    Ok(BuildResult {
        success,
        exit_code: output.status.code(),
        output: truncate_output(&clean, MAX_COMPILER_OUTPUT),
        diagnostics,
        binary: if success {
            Some(binary.to_string_lossy().to_string())
        } else {
            None
        },
        duration_ms,
        command: command_line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::detect_compilers;
    use crate::model::Severity;

    fn find_gpp() -> Option<PathBuf> {
        detect_compilers(&[], &[], &[])
            .into_iter()
            .find(|c| c.family == crate::model::CompilerFamily::Gcc)
            .map(|c| PathBuf::from(c.path))
    }

    #[test]
    fn standard_and_warning_flags_are_curated() {
        assert_eq!(standard_flag("c++20").unwrap(), "-std=c++20");
        assert!(standard_flag("c++14").is_err());
        assert!(warning_flags("strict").contains(&"-Wshadow"));
        assert!(!warning_flags("standard").contains(&"-Wshadow"));
    }

    #[test]
    fn builds_valid_source_and_reports_diagnostics() {
        let Some(gpp) = find_gpp() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let good = tmp.path().join("good.cpp");
        fs::write(&good, "int main() { return 0; }\n").unwrap();
        let out = tmp.path().join("build");
        let result = build_source(&good, &gpp, "c++20", "standard", &out).unwrap();
        assert!(result.success, "{}", result.output);
        assert!(result
            .binary
            .as_ref()
            .map(|b| Path::new(b).is_file())
            .unwrap_or(false));

        let bad = tmp.path().join("bad.cpp");
        fs::write(&bad, "int main() {\n    int x = 1;\n    return y;\n}\n").unwrap();
        let result = build_source(&bad, &gpp, "c++20", "standard", &out).unwrap();
        assert!(!result.success);
        assert!(result
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error && d.range.start.line == 2));
    }

    #[test]
    fn classifies_compiler_warnings() {
        let Some(gpp) = find_gpp() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let warn = tmp.path().join("warn.cpp");
        fs::write(
            &warn,
            "int main() {\n    int not_used = 1;\n    return 0;\n}\n",
        )
        .unwrap();
        let out = tmp.path().join("build");
        let result = build_source(&warn, &gpp, "c++20", "standard", &out).unwrap();
        let warning = result
            .diagnostics
            .iter()
            .find(|d| d.severity == Severity::Warning)
            .expect("unused variable warning");
        assert_eq!(warning.category.as_deref(), Some("simplify"));
    }
}
