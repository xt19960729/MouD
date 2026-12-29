//! Keep the WebView profile and the writable history in the same integrity zone.
use crate::store::Data;
use std::{
    ffi::OsString,
    fs::{self, File, TryLockError},
    io::{self, ErrorKind},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, SECURITY_MAX_SID_SIZE,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
    },
    System::{
        Com::CoTaskMemFree,
        SystemServices::SECURITY_MANDATORY_MEDIUM_RID,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
    UI::Shell::{FOLDERID_LocalAppDataLow, KF_FLAG_CREATE, SHGetKnownFolderPath},
};

const HISTORY: &str = "conversations.json";

pub(crate) fn low_integrity() -> io::Result<bool> {
    #[repr(C)]
    struct Label {
        header: TOKEN_MANDATORY_LABEL,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut buffer = Label {
        header: Default::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut token = null_mut();
    let mut length = 0;
    // The returned label points into the same aligned buffer. Read it before moving the buffer.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            (&raw mut buffer).cast(),
            size_of::<Label>() as u32,
            &mut length,
        );
        let error = (ok == 0).then(io::Error::last_os_error);
        CloseHandle(token);
        if let Some(error) = error {
            return Err(error);
        }
        let sid = buffer.header.Label.Sid;
        if sid.is_null() || *GetSidSubAuthorityCount(sid) != 1 {
            return Err(io::Error::other("无法识别 Windows 完整性级别"));
        }
        Ok(*GetSidSubAuthority(sid, 0) < SECURITY_MANDATORY_MEDIUM_RID as u32)
    }
}

pub(crate) fn local_low() -> io::Result<PathBuf> {
    let mut ptr = null_mut();
    // The shell allocates a NUL-terminated UTF-16 path for the current user.
    unsafe {
        let hr = SHGetKnownFolderPath(
            &FOLDERID_LocalAppDataLow,
            KF_FLAG_CREATE as u32,
            null_mut(),
            &mut ptr,
        );
        let result = if hr < 0 || ptr.is_null() {
            Err(io::Error::other(format!("无法定位 LocalLow：0x{hr:08X}")))
        } else {
            let mut len = 0;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            Ok(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(ptr, len),
            )))
        };
        CoTaskMemFree(ptr.cast());
        result
    }
}

pub struct Storage {
    pub file: PathBuf,
    pub webview: PathBuf,
    pub restricted: bool,
    pub warning: Option<String>,
    _lock: File,
    _original_lock: Option<File>,
}

fn lock(file: File) -> io::Result<File> {
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            ErrorKind::WouldBlock,
            "Tide 已在运行，请切换到现有窗口或先退出旧版。",
        )),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

impl Storage {
    pub fn open(normal: &Path, identifier: &str) -> io::Result<Self> {
        // Never load a lower-integrity WebView profile or workflows into a normal process.
        let low = if low_integrity()? {
            Some(local_low()?.join(identifier))
        } else {
            None
        };
        Self::prepare(normal, low.as_deref())
    }

    fn prepare(normal: &Path, low: Option<&Path>) -> io::Result<Self> {
        let root = low.unwrap_or(normal);
        let webview = root.join("webview");
        fs::create_dir_all(&webview)?;
        let instance = lock(
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(root.join("tide.lock"))?,
        )?;
        let mut warning = None;
        let mut original_lock = None;
        let dir = if low.is_some() {
            // Older versions lock the normal profile. A read handle is sufficient on Windows.
            match File::open(normal.join("tide.lock")) {
                Ok(file) => original_lock = Some(lock(file)?),
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            let dir = root.join("history");
            if !dir.try_exists()? {
                warning = import_history(normal, &dir)?;
            }
            dir
        } else {
            normal.to_owned()
        };
        Ok(Self {
            file: dir.join(HISTORY),
            webview,
            restricted: low.is_some(),
            warning,
            _lock: instance,
            _original_lock: original_lock,
        })
    }
}

// Publish the snapshot in one rename. A failed/interrupted copy must not replace a user's history.
fn import_history(source: &Path, dest: &Path) -> io::Result<Option<String>> {
    let original = source.join(HISTORY);
    if !original.try_exists()? {
        fs::create_dir(dest)?;
        return Ok(None);
    }
    if !fs::symlink_metadata(source)?.is_dir() || !fs::symlink_metadata(&original)?.is_file() {
        return Err(io::Error::other("原对话目录或文件是链接，未导入。"));
    }
    let bytes = fs::read(&original)?;
    let data = Data::parse_history(&bytes).map_err(io::Error::other)?;
    let stage = dest.with_file_name(format!("import-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| {
        let from = original.with_extension("attachments");
        let to = stage.join(HISTORY).with_extension("attachments");
        let mut missing = false;
        for file in data.chats.iter().chain(&data.archived_chats).flat_map(|c| {
            c.messages
                .iter()
                .flat_map(|m| &m.files)
                .chain(c.queue.iter().flat_map(|q| &q.files))
        }) {
            let Ok(content) = file.bytes(&from) else {
                missing = true;
                continue;
            };
            fs::create_dir_all(&to)?;
            let target = file.path(&to).map_err(io::Error::other)?;
            if !target.try_exists()? {
                fs::write(target, content)?;
            }
        }
        fs::write(stage.join(HISTORY), bytes)?;
        fs::rename(&stage, dest)?;
        Ok(missing.then(|| "已导入历史，部分原附件丢失或损坏，请重新添加。".into()))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        attachments::{Batch, Upload},
        store::Desktop,
    };

    fn sandbox() -> PathBuf {
        std::env::temp_dir().join(format!("tide-storage-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn normal_profile_and_cross_version_lock() {
        let root = sandbox();
        let normal = root.join("normal");
        let low = root.join("low");
        let primary = Storage::prepare(&normal, None).unwrap();
        assert_eq!(primary.file, normal.join(HISTORY));
        assert!(!primary.restricted);
        assert!(primary.webview.is_dir());
        assert_eq!(
            Storage::prepare(&normal, Some(&low)).err().unwrap().kind(),
            ErrorKind::WouldBlock
        );
        assert!(!low.join("history").exists());
        drop(primary);
        let restricted = Storage::prepare(&normal, Some(&low)).unwrap();
        assert!(restricted.restricted && restricted.webview.starts_with(&low));
        assert_eq!(
            Storage::prepare(&normal, Some(&low)).err().unwrap().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(
            Storage::prepare(&normal, None).err().unwrap().kind(),
            ErrorKind::WouldBlock
        );
        drop(restricted);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_once_preserves_attachments_and_saves_independently() {
        let root = sandbox();
        let normal = root.join("normal");
        let low = root.join("low");
        let original = normal.join(HISTORY);
        let mut desk = Desktop::load(original.clone(), root.clone()).unwrap();
        let attachments = desk.attachment_dir();
        let files = Batch::create(
            &attachments,
            vec![Upload {
                name: "test.txt".into(),
                mime: "text/plain".into(),
                data: "历史附件".into(),
            }],
        )
        .unwrap()
        .commit();
        let id = files[0].id.clone();
        let chat = desk.begin_with(None, "原记录", files);
        desk.finish(&chat, None);
        fs::write(attachments.join("unrelated.txt"), "not referenced").unwrap();
        let before = fs::read(&original).unwrap();
        let profile = Storage::prepare(&normal, Some(&low)).unwrap();
        let mut copy = Desktop::load(profile.file.clone(), root.clone()).unwrap();
        assert_eq!(copy.read_attachment(&id).unwrap(), "历史附件");
        assert!(!copy.attachment_dir().join("unrelated.txt").exists());
        assert_eq!(copy.data.active.as_deref(), Some(chat.as_str()));
        copy.data.chats[0].title = "只在备用目录更新".into();
        copy.save();
        assert!(copy.warning.is_none());
        drop(profile);
        let reopened = Storage::prepare(&normal, Some(&low)).unwrap();
        let saved = Desktop::load(reopened.file.clone(), root.clone()).unwrap();
        assert_eq!(saved.data.chats[0].title, "只在备用目录更新");
        assert_eq!(saved.read_attachment(&id).unwrap(), "历史附件");
        assert_eq!(fs::read(original).unwrap(), before);
        drop(reopened);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_windows_utf8_bom_history_without_touching_original() {
        let root = sandbox();
        let normal = root.join("normal");
        let low = root.join("low");
        fs::create_dir_all(&normal).unwrap();
        let bytes = b"\xef\xbb\xbf{\"cwd\":\"D:/project\",\"agent\":\"dsh\",\"chats\":[]}";
        fs::write(normal.join(HISTORY), bytes).unwrap();
        let profile = Storage::prepare(&normal, Some(&low)).unwrap();
        let loaded = Desktop::load(profile.file.clone(), root.clone()).unwrap();
        assert_eq!(loaded.data.agent, crate::agents::Agent::Dsh);
        assert_eq!(fs::read(normal.join(HISTORY)).unwrap(), bytes);
        drop(profile);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_source_does_not_publish_partial_history() {
        let root = sandbox();
        let normal = root.join("normal");
        let low = root.join("low");
        fs::create_dir_all(&normal).unwrap();
        fs::write(normal.join(HISTORY), b"{").unwrap();
        assert!(Storage::prepare(&normal, Some(&low)).is_err());
        assert!(!low.join("history").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
