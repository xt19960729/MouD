//! Project-local bytes, never Git state. Save only changed pairs outside the project.
use crate::{
    Access, Desktop,
    project_files::{allowed, resolve},
    store::now,
};
use base64::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    time::Instant,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_DISPOSITION_INFO, FileDispositionInfo,
    GetFileInformationByHandle, SetFileInformationByHandle,
};
const LIMIT: usize = 1024 * 1024;
const LINK: u32 = 0x400;
const OPEN_LINK: u32 = 0x00200000;
type Result<T> = std::result::Result<T, String>;

#[derive(Default, Clone)]
pub struct Scan {
    files: BTreeMap<String, Vec<u8>>,
    // Paths known to exist but too large or unreadable. Other new files can
    // still be restored if the directory walk itself was complete.
    excluded: BTreeSet<String>,
    partial: bool,
    overlap: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Review {
    pub key: String,
    pub message: usize,
    pub time: u64,
    pub partial: bool,
    pub overlap: bool,
    pub changes: Vec<Change>,
    pub size: usize,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: String,
    pub restored: bool,
}
#[derive(Serialize, Deserialize)]
struct Pair {
    path: String,
    before: Option<String>,
    after: Option<String>,
}
#[derive(Serialize)]
pub struct Preview {
    before: Option<String>,
    after: Option<String>,
    binary: bool,
}

fn include(name: &str) -> bool {
    let n = name.to_lowercase();
    allowed(name)
        && !n.starts_with('.')
        && !matches!(
            n.as_str(),
            "node_modules"
                | "target"
                | "dist"
                | "build"
                | "vendor"
                | "coverage"
                | "__pycache__"
                | "venv"
                | "out"
                | "credentials.json"
                | "secrets.json"
                | "auth.json"
        )
        && !n.ends_with(".keystore")
}
fn overlap(a: &Path, b: &Path) -> bool {
    let a = PathBuf::from(a.to_string_lossy().to_lowercase());
    let b = PathBuf::from(b.to_string_lossy().to_lowercase());
    a.starts_with(&b) || b.starts_with(&a)
}
fn ordinary(file: &File) -> bool {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file owns this live handle and info is writable.
    unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), &mut info) != 0
            && info.nNumberOfLinks == 1
            && info.dwFileAttributes & (LINK | 16) == 0
    }
}
fn bytes(file: &mut File) -> Option<Vec<u8>> {
    if !ordinary(file) {
        return None;
    }
    let mut buf = vec![];
    file.take((LIMIT + 1) as u64).read_to_end(&mut buf).ok()?;
    (buf.len() <= LIMIT).then_some(buf)
}
fn scan(root: &Path, history: &Path) -> Scan {
    let mut s = Scan::default();
    if resolve(root, "").is_err() || overlap(root, history) {
        s.partial = true;
        return s;
    }
    let start = Instant::now();
    let mut dirs = vec![String::new()];
    let mut budget = 12 * LIMIT;
    let mut visits = 0;
    while let Some(dir) = dirs.pop() {
        let Ok(base) = resolve(root, &dir) else {
            s.partial = true;
            continue;
        };
        let Ok(items) = fs::read_dir(base) else {
            s.partial = true;
            continue;
        };
        for item in items {
            visits += 1;
            if visits > 6000 || s.files.len() >= 2500 || start.elapsed().as_millis() > 1200 {
                s.partial = true;
                return s;
            }
            let Ok(entry) = item else {
                s.partial = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                s.partial = true;
                continue;
            };
            if !include(&name) {
                continue;
            }
            let path = if dir.is_empty() {
                name
            } else {
                format!("{dir}/{name}")
            };
            let Ok(meta) = entry.metadata() else {
                s.partial = true;
                continue;
            };
            if meta.file_attributes() & LINK != 0 {
                s.partial = true;
                continue;
            }
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            if !meta.is_file() || meta.len() > LIMIT.min(budget) as u64 {
                s.excluded.insert(path.to_lowercase());
                continue;
            }
            let data = OpenOptions::new()
                .read(true)
                .custom_flags(OPEN_LINK)
                .open(entry.path())
                .ok()
                .and_then(|mut f| bytes(&mut f));
            if let Some(data) = data.filter(|b| b.len() <= budget) {
                budget -= data.len();
                s.files.insert(path, data);
            } else {
                s.excluded.insert(path.to_lowercase());
            }
        }
    }
    s
}

fn target(root: &Path, path: &str) -> Result<PathBuf> {
    if !path.split('/').all(include) {
        return Err("不支持此文件路径。".into());
    }
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let parent = resolve(root, dir)?;
    if !parent.is_dir() {
        return Err("原目录不存在。".into());
    }
    Ok(parent.join(name))
}
fn missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
fn blob(history: &Path, key: &str) -> Result<PathBuf> {
    let id = uuid::Uuid::parse_str(key).map_err(|_| "无效快照")?;
    Ok(history
        .with_extension("snapshots")
        .join(format!("{id}.json")))
}
impl Review {
    fn create(root: &Path, history: &Path, message: usize, old: Scan) -> Self {
        let new = scan(root, history);
        let mut r = Self {
            key: uuid::Uuid::new_v4().to_string(),
            message,
            time: now(),
            partial: old.partial
                || new.partial
                || !old.excluded.is_empty()
                || !new.excluded.is_empty(),
            overlap: old.overlap,
            changes: vec![],
            size: 0,
        };
        let mut pairs = vec![];
        let prior_names = old
            .files
            .keys()
            .map(|s| s.to_lowercase())
            .collect::<BTreeSet<_>>();
        for name in old
            .files
            .keys()
            .chain(new.files.keys())
            .collect::<BTreeSet<_>>()
        {
            let (a, b) = (old.files.get(name), new.files.get(name));
            if a == b {
                continue;
            }
            let kind = match (a, b) {
                (None, _)
                    if old.partial
                        || old.excluded.contains(&name.to_lowercase())
                        || prior_names.contains(&name.to_lowercase()) =>
                {
                    "unknown"
                }
                (None, _) => "added",
                (_, None) if !target(root, name).is_ok_and(|p| missing(&p)) => {
                    r.partial = true;
                    continue;
                }
                (_, None) => "deleted",
                _ => "modified",
            };
            r.changes.push(Change {
                path: name.clone(),
                kind: kind.into(),
                restored: false,
            });
            pairs.push(Pair {
                path: name.clone(),
                before: a.map(|v| BASE64_STANDARD.encode(v)),
                after: b.map(|v| BASE64_STANDARD.encode(v)),
            });
        }
        if !pairs.is_empty() {
            let path = blob(history, &r.key).unwrap();
            let save = || -> std::io::Result<usize> {
                fs::create_dir_all(path.parent().unwrap())?;
                let mut f = File::create_new(&path)?;
                serde_json::to_writer(&mut f, &pairs)?;
                f.sync_all()?;
                Ok(f.metadata()?.len() as usize)
            };
            match save() {
                Ok(size) => r.size = size,
                Err(_) => {
                    r.partial = true;
                    let _ = fs::remove_file(path);
                }
            }
        }
        r
    }
    pub fn discard(&self, history: &Path) {
        if let Ok(path) = blob(history, &self.key) {
            let _ = fs::remove_file(path);
        }
    }
    fn pairs(&self, history: &Path) -> Result<Vec<Pair>> {
        let path = blob(history, &self.key)?;
        let data = fs::read(path).map_err(|_| "快照不可用或已被清理。")?;
        let pairs: Vec<Pair> = serde_json::from_slice(&data).map_err(|_| "快照内容损坏。")?;
        if data.len() != self.size
            || pairs.len() != self.changes.len()
            || pairs
                .iter()
                .zip(&self.changes)
                .any(|(p, c)| p.path != c.path)
        {
            return Err("快照与变更列表不一致。".into());
        }
        Ok(pairs)
    }
    pub fn preview(&self, history: &Path, index: usize) -> Result<Preview> {
        let pairs = self.pairs(history)?;
        let p = pairs.get(index).ok_or("文件不存在")?;
        let mut binary = false;
        let mut text = |s: &Option<String>| {
            let buf = decode(s)?;
            Ok::<_, String>(buf.and_then(|b| match String::from_utf8(b) {
                Ok(s) if !s.contains('\0') => Some(s),
                _ => {
                    binary = true;
                    None
                }
            }))
        };
        Ok(Preview {
            before: text(&p.before)?,
            after: text(&p.after)?,
            binary,
        })
    }
}
fn decode(s: &Option<String>) -> Result<Option<Vec<u8>>> {
    s.as_ref()
        .map(|x| {
            BASE64_STANDARD
                .decode(x)
                .map_err(|_| "快照内容损坏。".into())
        })
        .transpose()
}

// Keep every existing target locked between validation and commit. Never
// truncate a path by name. Missing files are reserved via CREATE_NEW only.
struct Locked {
    index: usize,
    path: PathBuf,
    file: Option<File>,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}
fn disposition(f: &File, delete: bool) -> std::io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    // SAFETY: valid handle and FILE_DISPOSITION_INFO for this synchronous call.
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn write_bytes(f: &mut File, data: &[u8]) -> std::io::Result<()> {
    f.rewind()?;
    f.write_all(data)?;
    f.set_len(data.len() as u64)?;
    f.sync_all()
}
fn restore(root: &Path, history: &Path, r: &mut Review, index: Option<usize>) -> Result<()> {
    if r.overlap {
        return Err("有并行任务修改同一工作区，禁止自动回滚。".into());
    }
    let mut locks = vec![];
    for (i, p) in r.pairs(history)?.into_iter().enumerate() {
        let change = &r.changes[i];
        if index.is_some_and(|j| j != i) || change.restored {
            continue;
        }
        if change.kind == "unknown" {
            return Err("存在无法确认原状态的文件，请单独回滚其他文件。".into());
        }
        let path = target(root, &p.path)?;
        let before = decode(&p.before)?;
        let after = decode(&p.after)?;
        let mismatch = || format!("{} 已变化、被占用或不再安全，未回滚。", p.path);
        let file = if let Some(expected) = &after {
            let mut opts = OpenOptions::new();
            opts.share_mode(0).custom_flags(OPEN_LINK);
            if before.is_none() {
                opts.access_mode(0x80000000 | 0x10000);
            } else {
                opts.read(true).write(true);
            }
            let mut f = opts.open(&path).map_err(|_| mismatch())?;
            if bytes(&mut f).as_ref() != Some(expected) {
                return Err(mismatch());
            }
            Some(f)
        } else {
            if !missing(&path) || before.is_none() {
                return Err(mismatch());
            }
            None
        };
        locks.push(Locked {
            index: i,
            path,
            file,
            before,
            after,
        });
    }
    if locks.is_empty() {
        return Err("没有可回滚的文件。".into());
    }
    let mut touched = 0;
    let result = (|| -> std::io::Result<()> {
        for item in &mut locks {
            if item.file.is_none() {
                item.file = Some(
                    OpenOptions::new()
                        .access_mode(0x40000000 | 0x10000)
                        .write(true)
                        .create_new(true)
                        .share_mode(0)
                        .custom_flags(OPEN_LINK)
                        .open(&item.path)?,
                );
            }
            touched += 1;
            let f = item.file.as_mut().unwrap();
            match &item.before {
                Some(data) => write_bytes(f, data)?,
                None => disposition(f, true)?,
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let mut ok = true;
        for item in locks.iter_mut().take(touched).rev() {
            let f = item.file.as_mut().unwrap();
            ok &= match (&item.before, &item.after) {
                (None, _) => disposition(f, false),
                (_, None) => disposition(f, true),
                (_, Some(data)) => write_bytes(f, data),
            }
            .is_ok()
        }
        return Err(format!(
            "回滚失败：{e}。{}",
            if ok {
                "已撤销本次操作。"
            } else {
                "部分文件可能未恢复，请核对快照！"
            }
        ));
    }
    for item in locks {
        r.changes[item.index].restored = true
    }
    Ok(())
}
impl Desktop {
    pub fn prepare_flow_scan(&mut self, id: &str) {
        if let Some(c) = self.data.chats.iter().find(|c| c.id == id)
            && let Some(s) = self.before_run(&c.cwd)
        {
            self.attach_scan(id, s);
        }
    }
    pub fn before_run(&self, root: &Path) -> Option<Scan> {
        (self.access_for(root) == Ok(Access::WorkspaceWrite)).then(|| scan(root, &self.file))
    }
    pub fn attach_scan(&mut self, id: &str, mut scan: Scan) {
        let root = &self.data.chats.iter().find(|c| c.id == id).unwrap().cwd;
        for c in &self.data.chats {
            if c.id != id
                && overlap(root, &c.cwd)
                && let Some(other) = self.runs.get_mut(&c.id).and_then(|r| r.scan.as_mut())
            {
                other.overlap = true;
                scan.overlap = true;
            }
        }
        self.runs.get_mut(id).unwrap().scan = Some(scan)
    }
    pub fn finish_scan(&mut self, id: &str, scan: Scan) {
        let Some(chat) = self.data.chats.iter_mut().find(|c| c.id == id) else {
            return;
        };
        let r = Review::create(&chat.cwd, &self.file, chat.messages.len() - 1, scan);
        chat.reviews.push(r);
        let mut all = self
            .data
            .chats
            .iter()
            .chain(&self.data.archived_chats)
            .flat_map(|c| &c.reviews)
            .map(|r| (r.time, r.key.clone(), r.size))
            .collect::<Vec<_>>();
        all.sort_by_key(|x| std::cmp::Reverse(x.0));
        let mut total = 0;
        let keep = all
            .into_iter()
            .take(30)
            .take_while(|x| {
                total += x.2;
                total <= 128 * LIMIT
            })
            .map(|x| x.1)
            .collect::<BTreeSet<_>>();
        for c in self
            .data
            .chats
            .iter_mut()
            .chain(&mut self.data.archived_chats)
        {
            c.reviews.retain(|r| {
                if keep.contains(&r.key) {
                    true
                } else {
                    r.discard(&self.file);
                    false
                }
            })
        }
    }
    pub fn rollback(&mut self, root: &Path, key: &str, index: Option<usize>) -> Result<()> {
        if self.data.cwd != root || self.access_for(root)? != Access::WorkspaceWrite {
            return Err("请在原项目开启工作区读写。".into());
        }
        if self
            .data
            .chats
            .iter()
            .any(|c| overlap(root, &c.cwd) && self.runs.contains_key(&c.id))
        {
            return Err("工作区仍有任务在运行。".into());
        }
        crate::store::check_write(root)?;
        let r = self
            .data
            .chats
            .iter_mut()
            .filter(|c| c.cwd == root)
            .flat_map(|c| &mut c.reviews)
            .find(|r| r.key == key)
            .ok_or("快照不存在。")?;
        restore(root, &self.file, r, index)?;
        self.save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Workspace(PathBuf);
    impl Workspace {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!("tide-review-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&base).unwrap();
            fs::create_dir(base.join("work")).unwrap();
            Self(dunce::canonicalize(base).unwrap())
        }
        fn root(&self) -> PathBuf {
            self.0.join("work")
        }
        fn db(&self) -> PathBuf {
            self.0.join("history.json")
        }
    }
    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn saved_review_conflicts_and_byte_exact_rollback() {
        let w = Workspace::new();
        let root = w.root();
        let mut desk = Desktop::load(w.db(), root.clone()).unwrap();
        assert!(desk.before_run(&root).is_none());
        desk.set_access(&root, Access::WorkspaceWrite).unwrap();
        fs::write(root.join("a.txt"), "本地未提交\r\n").unwrap();
        fs::write(root.join("b.bin"), [0, 1, 255]).unwrap();
        fs::write(root.join(".env"), "local").unwrap();
        let scan = desk.before_run(&root).unwrap();
        let id = desk.begin_with(None, "run", vec![]);
        desk.attach_scan(&id, scan);
        fs::write(root.join("a.txt"), "agent").unwrap();
        fs::remove_file(root.join("b.bin")).unwrap();
        fs::write(root.join("c.txt"), "new").unwrap();
        fs::write(root.join(".env"), "ignored").unwrap();
        desk.finish(&id, None);
        let mut desk = Desktop::load(w.db(), root.clone()).unwrap();
        let r = &desk.data.chats[0].reviews[0];
        assert_eq!(r.changes.len(), 3);
        assert_eq!(
            r.preview(&w.db(), 0).unwrap().before.as_deref(),
            Some("本地未提交\r\n")
        );
        assert!(r.preview(&w.db(), 1).unwrap().binary);
        let key = r.key.clone();
        fs::write(root.join("c.txt"), "later").unwrap();
        assert!(desk.rollback(&root, &key, None).is_err());
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"agent");
        assert!(!root.join("b.bin").exists());
        assert_eq!(fs::read(root.join("c.txt")).unwrap(), b"later");
        desk.rollback(&root, &key, Some(1)).unwrap();
        assert_eq!(fs::read(root.join("b.bin")).unwrap(), [0, 1, 255]);
        fs::write(root.join("c.txt"), "new").unwrap();
        desk.rollback(&root, &key, None).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("a.txt")).unwrap(),
            "本地未提交\r\n"
        );
        assert!(!root.join("c.txt").exists());
        assert_eq!(fs::read(root.join(".env")).unwrap(), b"ignored");
        assert!(desk.rollback(&root, &key, None).is_err());
    }
    #[test]
    fn overlapping_jobs_and_replaced_hardlinks_block_restore() {
        let w = Workspace::new();
        let root = w.root();
        let mut d = Desktop::load(w.db(), root.clone()).unwrap();
        d.set_access(&root, Access::WorkspaceWrite).unwrap();
        let a = d.begin_for(None, None, "first", vec![]);
        d.prepare_flow_scan(&a);
        let b = d.begin_for(None, None, "second", vec![]);
        d.prepare_flow_scan(&b);
        fs::write(root.join("foo"), "new").unwrap();
        d.finish(&a, None);
        d.finish(&b, None);
        assert!(d.data.chats.iter().all(|c| c.reviews[0].overlap));
        let key = d.data.chats[0].reviews[0].key.clone();
        assert!(d.rollback(&root, &key, None).is_err());
        let c = d.begin_for(None, None, "third", vec![]);
        d.prepare_flow_scan(&c);
        fs::write(root.join("foo"), "changed").unwrap();
        d.finish(&c, None);
        let key = d.data.chats[0].reviews[0].key.clone();
        fs::hard_link(root.join("foo"), w.0.join("outside")).unwrap();
        assert!(d.rollback(&root, &key, None).is_err());
        assert_eq!(fs::read(w.0.join("outside")).unwrap(), b"changed");
        assert!(target(&root, "../outside").is_err());
        assert!(target(&root, "src/../../x").is_err());
    }
    #[test]
    fn partial_before_cannot_treat_existing_file_as_creation() {
        let w = Workspace::new();
        let root = w.root();
        fs::write(root.join("large"), vec![1; LIMIT + 1]).unwrap();
        let old = scan(&root, &w.db());
        fs::write(root.join("large"), "small").unwrap();
        let mut r = Review::create(&root, &w.db(), 1, old);
        assert!(r.partial);
        assert_eq!(r.changes[0].kind, "unknown");
        assert!(restore(&root, &w.db(), &mut r, None).is_err());
        assert!(root.join("large").exists());
    }
}
