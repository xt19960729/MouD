//! Read-only, on-demand browsing of a single directory in the current project.
use base64::prelude::*;
use serde::Serialize;
use std::{
    fs,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const LIMIT: usize = 2000;
const TEXT: usize = 256 * 1024;
const IMAGE: usize = 5 * 1024 * 1024;
const REPARSE: u32 = 0x400;
const INVALID: &str = "只能访问当前项目内的普通文件和目录，不支持链接或受保护的文件。";

#[derive(Serialize)]
pub struct Entry {
    name: String,
    folder: bool,
    size: u64,
    modified: u64,
}
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum View {
    Directory { entries: Vec<Entry>, limited: bool },
    Text { data: String, clipped: bool },
    Image { data: String },
    Pdf { data: String },
    Unsupported,
}

pub(crate) fn allowed(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap_or("").trim();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', ':', '/', '"', '*', '?', '|', '<', '>'])
        && !name.chars().any(char::is_control)
        && !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !(stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
        && !matches!(
            lower.as_str(),
            ".git" | ".ssh" | ".aws" | ".npmrc" | ".netrc" | ".env" | "id_rsa" | "id_ed25519"
        )
        && !lower.starts_with(".env.")
        && ![".key", ".pem", ".pfx", ".p12"]
            .iter()
            .any(|ext| lower.ends_with(ext))
}

pub(crate) fn resolve(cwd: &Path, relative: &str) -> Result<PathBuf, String> {
    if !cwd.is_absolute() || cwd.parent().is_none() || relative.len() > 32767 {
        return Err(INVALID.into());
    }
    let root = dunce::canonicalize(cwd).map_err(|_| "项目文件夹不存在。")?;
    if root != cwd {
        return Err("项目路径已变化，请重新添加文件夹。".into());
    }
    let mut path = root.clone();
    if !relative.is_empty() {
        for name in relative.split('/') {
            if !allowed(name) {
                return Err(INVALID.into());
            }
            path.push(name);
            let meta = fs::symlink_metadata(&path).map_err(|_| "文件不存在或无法读取，请刷新。")?;
            if meta.file_attributes() & REPARSE != 0 {
                return Err(INVALID.into());
            }
        }
    }
    let actual = dunce::canonicalize(&path).map_err(|_| "无法读取路径。")?;
    if !actual.starts_with(&root) {
        return Err(INVALID.into());
    }
    Ok(actual)
}

pub fn browse(cwd: &Path, relative: &str) -> Result<View, String> {
    let path = resolve(cwd, relative)?;
    if path.is_dir() {
        let mut entries = Vec::new();
        let mut limited = false;
        for entry in fs::read_dir(path).map_err(|_| "无法读取项目目录。")? {
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !allowed(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & REPARSE != 0 || !(meta.is_dir() || meta.is_file()) {
                continue;
            }
            if entries.len() >= LIMIT {
                limited = true;
                break;
            }
            entries.push(Entry {
                name,
                folder: meta.is_dir(),
                size: meta.len(),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |t| t.as_millis() as u64),
            })
        }
        return Ok(View::Directory { entries, limited });
    }

    read_view(cwd, relative, &path, false)
}

fn open_regular(
    cwd: &Path,
    relative: &str,
    path: &Path,
) -> Result<(fs::File, fs::Metadata), String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000) // FILE_FLAG_OPEN_REPARSE_POINT
        .open(&path)
        .map_err(|_| "文件无法打开。")?;
    let meta = file.metadata().map_err(|_| "无法读取文件信息。")?;
    if !meta.is_file() || meta.file_attributes() & REPARSE != 0 || resolve(cwd, relative)? != path {
        return Err(INVALID.into());
    }
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // Only single-link files can be served as project resources.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
    {
        return Err(INVALID.into());
    }
    Ok((file, meta))
}

pub fn resource(cwd: &Path, relative: &str, max: usize) -> Result<Vec<u8>, String> {
    let path = resolve(cwd, relative)?;
    let (file, meta) = open_regular(cwd, relative, &path)?;
    if meta.len() > max as u64 {
        return Err("文件超出预览上限。".into());
    }
    let mut data = vec![];
    file.take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "读取预览资源失败。")?;
    if data.len() > max {
        return Err("文件超出预览上限。".into());
    }
    Ok(data)
}

pub fn preview(cwd: &Path, relative: &str) -> Result<View, String> {
    let path = resolve(cwd, relative)?;
    if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
    {
        let bytes = resource(cwd, relative, 16 * 1024 * 1024)?;
        if !bytes.starts_with(b"%PDF-") {
            return Err("不是有效的 PDF 文件。".into());
        }
        return Ok(View::Pdf {
            data: BASE64_STANDARD.encode(bytes),
        });
    }
    read_view(cwd, relative, &path, true)
}
fn read_view(cwd: &Path, relative: &str, path: &Path, large: bool) -> Result<View, String> {
    let (file, meta) = open_regular(cwd, relative, path)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif");
    if image && meta.len() > IMAGE as u64 {
        return Ok(View::Unsupported);
    }
    let limit = if image {
        IMAGE
    } else if large {
        2 * 1024 * 1024
    } else {
        TEXT
    };
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取文件失败。")?;
    if image {
        if bytes.len() > IMAGE {
            return Ok(View::Unsupported);
        }
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "webp"
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            "gif"
        } else {
            return Ok(View::Unsupported);
        };
        return Ok(View::Image {
            data: format!("data:image/{mime};base64,{}", BASE64_STANDARD.encode(bytes)),
        });
    }
    if bytes.contains(&0) {
        return Ok(View::Unsupported);
    }
    let clipped = bytes.len() > limit;
    bytes.truncate(limit);
    let data = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(e) if clipped && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap()
        }
        Err(_) => return Ok(View::Unsupported),
    };
    Ok(View::Text {
        data: data.trim_start_matches('\u{feff}').to_owned(),
        clipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_browser_limits_paths_and_reads_static_content() {
        let root = std::env::temp_dir().join(format!("tide-files-{}", uuid::Uuid::new_v4()));
        let sub = root.join("设计");
        fs::create_dir_all(&sub).unwrap();
        let root = dunce::canonicalize(&root).unwrap();
        fs::write(root.join(".env.local"), "private").unwrap();
        fs::write(sub.join("页面.html"), "<h1>预览</h1>").unwrap();
        fs::write(sub.join("test.bin"), [1, 0, 1]).unwrap();
        fs::write(sub.join("large.md"), "中".repeat(TEXT)).unwrap();
        for invalid in [
            "..",
            "../a",
            "/",
            "C:/test",
            "设计\\页面.html",
            "NUL.txt",
            "a:b",
            ".env.local",
            "设计/../设计",
            ".git",
        ] {
            assert!(browse(&root, invalid).is_err(), "{invalid}");
        }
        let View::Directory { entries, .. } = browse(&root, "").unwrap() else {
            panic!()
        };
        assert_eq!(entries.len(), 1);
        assert!(entries[0].folder);
        assert!(
            matches!(browse(&root,"设计/页面.html"),Ok(View::Text{data,clipped:false}) if data=="<h1>预览</h1>")
        );
        assert!(matches!(
            browse(&root, "设计/test.bin"),
            Ok(View::Unsupported)
        ));
        assert!(
            matches!(browse(&root,"设计/large.md"),Ok(View::Text{data,clipped:true}) if data.len()==TEXT-1)
        );
        fs::write(sub.join("logo.png"), include_bytes!("../icons/icon.png")).unwrap();
        assert!(
            matches!(browse(&root,"设计/logo.png"),Ok(View::Image{data}) if data.starts_with("data:image/png;base64,"))
        );
        fs::remove_dir_all(root).unwrap()
    }
}
