use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::util::{detect_eol, file_mtime_ms, normalize_newlines};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileReadResult {
    pub path: String,
    pub content: String,
    pub eol: String,
    pub bom: bool,
    pub mtime_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileWriteResult {
    pub path: String,
    pub mtime_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PathGuard {
    roots: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl PathGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant_root(&mut self, path: &Path) -> Result<(), String> {
        let canonical = fs::canonicalize(path).map_err(|e| format!("无法打开目录: {e}"))?;
        if !canonical.is_dir() {
            return Err("所选路径不是目录".to_string());
        }
        if !self.roots.contains(&canonical) {
            self.roots.push(canonical);
        }
        Ok(())
    }

    pub fn grant_file(&mut self, path: &Path) -> Result<(), String> {
        if path.exists() {
            let canonical = fs::canonicalize(path).map_err(|e| format!("无法打开文件: {e}"))?;
            if !canonical.is_file() {
                return Err("所选路径不是文件".to_string());
            }
            if !self.files.contains(&canonical) {
                self.files.push(canonical);
            }
        } else {
            let parent = path.parent().ok_or_else(|| "路径没有父目录".to_string())?;
            let parent = fs::canonicalize(parent).map_err(|e| format!("无法打开父目录: {e}"))?;
            let file = parent.join(path.file_name().ok_or_else(|| "缺少文件名".to_string())?);
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
        Ok(())
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn allowed_path(&self, path: &Path) -> Result<PathBuf, String> {
        let normalized = self.normalize(path)?;
        if self.is_allowed_normalized(&normalized) {
            Ok(normalized)
        } else {
            Err("路径不在已授权的工作区或文件中".to_string())
        }
    }

    pub fn is_allowed(&self, path: &Path) -> bool {
        self.normalize(path)
            .map(|p| self.is_allowed_normalized(&p))
            .unwrap_or(false)
    }

    fn normalize(&self, path: &Path) -> Result<PathBuf, String> {
        if path.exists() {
            return fs::canonicalize(path).map_err(|e| format!("无法解析路径: {e}"));
        }
        // A save-as target or new file does not exist yet; authorize it by its canonical parent.
        let parent = path.parent().ok_or_else(|| "路径没有父目录".to_string())?;
        if !parent.exists() {
            return Err("父目录不存在".to_string());
        }
        let parent = fs::canonicalize(parent).map_err(|e| format!("无法解析父目录: {e}"))?;
        let name = path.file_name().ok_or_else(|| "缺少文件名".to_string())?;
        Ok(parent.join(name))
    }

    fn is_allowed_normalized(&self, normalized: &Path) -> bool {
        if self.files.iter().any(|f| f == normalized) {
            return true;
        }
        self.roots.iter().any(|root| normalized.starts_with(root))
    }
}

pub fn read_text_file(path: &Path) -> Result<FileReadResult, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
    if bytes.contains(&0) {
        return Err("这是一个二进制文件，不能作为 C++ 文本打开".to_string());
    }
    let (bom, body) = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (true, &bytes[3..])
    } else {
        (false, bytes.as_slice())
    };
    let text = std::str::from_utf8(body)
        .map_err(|_| "文件不是有效的 UTF-8 编码；为避免破坏内容，未打开".to_string())?;
    let eol = detect_eol(text).to_string();
    let content = normalize_newlines(text);
    Ok(FileReadResult {
        path: path.to_string_lossy().to_string(),
        content,
        eol,
        bom,
        mtime_ms: file_mtime_ms(path).unwrap_or(0),
    })
}

pub fn write_text_file(
    path: &Path,
    content: &str,
    eol: &str,
    bom: bool,
    expected_mtime_ms: Option<i64>,
) -> Result<FileWriteResult, String> {
    if let Some(expected) = expected_mtime_ms {
        match file_mtime_ms(path) {
            Some(actual) if actual == expected => {}
            Some(_) => return Err("CONFLICT: 文件在磁盘上已被外部修改".to_string()),
            None => return Err("CONFLICT: 文件已不存在".to_string()),
        }
    }
    let eol = match eol {
        "\r\n" => "\r\n",
        "\r" => "\r",
        _ => "\n",
    };
    let mut normalized = normalize_newlines(content);
    if eol != "\n" {
        normalized = normalized.replace('\n', eol);
    }
    let mut output = Vec::with_capacity(normalized.len() + 3);
    if bom {
        output.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    output.extend_from_slice(normalized.as_bytes());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let mut file = fs::File::create(path).map_err(|e| format!("写入文件失败: {e}"))?;
    file.write_all(&output)
        .map_err(|e| format!("写入文件失败: {e}"))?;
    file.sync_all().ok();
    Ok(FileWriteResult {
        path: path.to_string_lossy().to_string(),
        mtime_ms: file_mtime_ms(path).unwrap_or(0),
    })
}

pub fn list_directory(path: &Path) -> Result<Vec<FileEntry>, String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| format!("无法读取目录: {e}"))? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        entries.push(FileEntry {
            name,
            path: entry.path().to_string_lossy().to_string(),
            is_dir: meta.is_dir(),
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

pub fn remove_path(path: &Path, recursive: bool) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("无法访问待删除路径: {e}"))?;
    if meta.is_file() || meta.file_type().is_symlink() {
        fs::remove_file(path).map_err(|e| format!("删除失败: {e}"))
    } else if recursive {
        fs::remove_dir_all(path).map_err(|e| format!("删除失败: {e}"))
    } else {
        fs::remove_dir(path).map_err(|e| format!("目录非空：{e}"))
    }
}

pub fn rename_path(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err("目标路径已存在".to_string());
    }
    fs::rename(from, to).map_err(|e| format!("重命名失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_bom_and_crlf_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("main.cpp");
        fs::write(&path, b"\xEF\xBB\xBFint main(){\r\n return 0;\r\n}\r\n").unwrap();
        let read = read_text_file(&path).unwrap();
        assert!(read.bom);
        assert_eq!(read.eol, "\r\n");
        assert_eq!(read.content, "int main(){\n return 0;\n}\n");
        write_text_file(
            &path,
            &read.content,
            &read.eol,
            read.bom,
            Some(read.mtime_ms),
        )
        .unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(bytes.windows(4).any(|w| w == b"{\r\n "));
    }

    #[test]
    fn rejects_external_modification() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("main.cpp");
        fs::write(&path, "int main(){}\n").unwrap();
        let read = read_text_file(&path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        fs::write(&path, "int main(){ return 1; }\n").unwrap();
        let error = write_text_file(&path, "x", "\n", false, Some(read.mtime_ms)).unwrap_err();
        assert!(error.starts_with("CONFLICT:"));
    }

    #[test]
    fn rejects_invalid_utf8() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bad.cpp");
        fs::write(&path, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(read_text_file(&path).is_err());
    }

    #[test]
    fn guard_blocks_paths_outside_authorized_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside.cpp");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("inside.cpp"), "").unwrap();
        fs::write(&outside, "").unwrap();
        let mut guard = PathGuard::new();
        guard.grant_root(&root).unwrap();
        assert!(guard.allowed_path(&root.join("inside.cpp")).is_ok());
        assert!(guard.allowed_path(&outside).is_err());
    }
}
