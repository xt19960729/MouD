use crate::agents::{self, Access, Agent, Mode, Tool};
use crate::catalog::{Catalog, Selection};
use crate::workflow::{self, Library, NodeResult, Snapshot, Status};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Serialize, Deserialize, Clone)]
pub struct Message {
    #[serde(default)]
    pub files: Vec<crate::attachments::File>,
    #[serde(default)]
    pub progress: crate::stream::Progress,
    pub role: String,
    /// The agent that produced an assistant message. Missing on older records.
    #[serde(default)]
    pub agent: Option<Agent>,
    #[serde(default)]
    pub nodes: Vec<NodeResult>,
    pub text: String,
    pub pending: bool,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Chat {
    #[serde(default)]
    pub queue: Vec<crate::tasks::Queued>,
    #[serde(default)]
    pub hold: Option<String>,
    #[serde(default)]
    pub reviews: Vec<crate::review::Review>,
    #[serde(default)]
    pub pinned: bool,
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub updated: u128,
    pub agent: Agent,
    #[serde(default)]
    pub selection: Selection,
    /// The visible transcript must be carried into the next turn's native session.
    #[serde(default)]
    pub handoff: bool,
    #[serde(default)]
    pub workflow: Option<Snapshot>,
    pub session: Option<String>,
    pub messages: Vec<Message>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Project {
    #[serde(default)]
    pub memory: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub access: Access,
    pub path: PathBuf,
    pub name: String,
}
pub(crate) fn same_project(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

fn validate_workspace(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_dir() || path.parent().is_none() {
        return Err("请选择有效的项目文件夹，不能授权整个磁盘。".into());
    }
    let resolved = dunce::canonicalize(path).map_err(|_| "无法验证项目路径。")?;
    if !same_project(&resolved, path) {
        return Err("项目路径已变化，请重新添加文件夹再授权。".into());
    }
    Ok(())
}

// Test effective Windows access, not just ACL flags. Opening with CREATE_NEW
// and delete-on-close avoids replacing user files or leaving stale probes.
pub(crate) fn check_write(path: &Path) -> Result<(), String> {
    use std::io::{Read, Seek};
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x04000000;
    validate_workspace(path)?;
    let name = path.join(format!(".tide-write-{}.tmp", uuid::Uuid::new_v4()));
    let check = || -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&name)?;
        file.write_all(b"Tide")?;
        file.rewind()?;
        let mut data = [0; 4];
        file.read_exact(&mut data)?;
        if &data != b"Tide" {
            return Err(std::io::Error::other("读回校验失败"));
        }
        Ok(())
    };
    check().map_err(|e| {
        let hint = if crate::storage::low_integrity().unwrap_or(false) {
            "当前进程受 Windows 限制，请退出后从常规安装目录启动 Tide，或切换为只读。"
        } else {
            "请检查文件夹的创建和删除权限，或切换为只读。"
        };
        format!("无法写入项目 {}：{e}。{hint}", path.display())
    })
}

impl Project {
    fn from_path(path: &Path) -> Self {
        let path = dunce::simplified(path).to_owned();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self {
            path,
            memory: String::new(),
            muted: false,
            name,
            access: Access::default(),
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Data {
    #[serde(default)]
    pub quiet: bool,
    pub cwd: PathBuf,
    pub agent: Agent,
    pub active: Option<String>,
    #[serde(default)]
    pub flow: Option<String>,
    #[serde(default)]
    pub preferences: HashMap<Agent, Selection>,
    #[serde(default)]
    pub modes: HashMap<Agent, Mode>,
    #[serde(default)]
    pub library: Library,
    #[serde(default)]
    pub projects: Vec<Project>,
    pub chats: Vec<Chat>,
    // Persist only in history, never send archived conversations to open windows.
    #[serde(default, skip_serializing)]
    pub archived_chats: Vec<Chat>,
}

impl Data {
    fn discover_tools(&self) -> Vec<Tool> {
        let mut tools = agents::discover();
        for tool in &mut tools {
            if let Some(mode) = self.modes.get(&tool.id) {
                tool.select_mode(*mode);
            }
        }
        tools
    }

    // Windows editors can prepend a UTF-8 BOM. Strip just that signature,
    // never discard malformed history or rewrite a file merely by opening it.
    pub(crate) fn parse_history(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
    }
}
#[derive(Serialize, Clone, Default)]
pub struct Run {
    #[serde(skip)]
    pub scan: Option<crate::review::Scan>,
    #[serde(skip)]
    pub settings: Selection,
    pub status: String,
    #[serde(skip)]
    pub generation: u64,
    #[serde(skip)]
    pub pid: Option<u32>,
    #[serde(skip)]
    pub branches: HashMap<usize, u32>,
}
#[derive(Serialize, Clone)]
pub struct Desktop {
    #[serde(skip)]
    pub completed: Vec<String>,
    #[serde(flatten)]
    pub data: Data,
    pub tools: Vec<Tool>,
    pub catalogs: HashMap<Agent, Catalog>,
    #[serde(skip)]
    pub revision: u64,
    #[serde(skip)]
    pub studio_opened: bool,
    pub runs: HashMap<String, Run>,
    pub warning: Option<String>,
    pub maximized: bool,
    #[serde(skip)]
    pub generation: u64,
    pub restricted: bool,
    pub(crate) file: PathBuf,
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Desktop {
    pub fn load(file: PathBuf, cwd: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        let mut data: Data = if file.try_exists()? {
            Data::parse_history(&fs::read(&file)?)?
        } else {
            Data {
                quiet: false,
                cwd: cwd.clone(),
                agent: Agent::Codex,
                active: None,
                flow: None,
                preferences: HashMap::new(),
                modes: HashMap::new(),
                library: Library::default(),
                projects: vec![Project::from_path(&cwd)],
                chats: vec![],
                archived_chats: vec![],
            }
        };
        let tools = data.discover_tools();
        // Windows canonicalization adds a verbatim prefix that older chat paths lack.
        // Normalize lexically, without opening every historical directory on startup.
        let mut known = std::collections::HashSet::new();
        data.projects.retain_mut(|project| {
            project.path = dunce::simplified(&project.path).to_owned();
            known.insert(project.path.to_string_lossy().to_lowercase())
        });
        for path in
            std::iter::once(&mut data.cwd).chain(data.chats.iter_mut().map(|chat| &mut chat.cwd))
        {
            *path = dunce::simplified(path).to_owned();
            if !path.as_os_str().is_empty() && known.insert(path.to_string_lossy().to_lowercase()) {
                data.projects.push(Project::from_path(path));
            }
        }
        workflow::migrate_library(&mut data.library);
        for c in data.chats.iter_mut().chain(&mut data.archived_chats) {
            workflow::migrate_chat(c);
            c.pause("重启后请确认再继续");
            if let Some(m) = c.messages.last_mut().filter(|m| m.pending) {
                m.pending = false;
                m.progress.finish(now());
                for n in &mut m.nodes {
                    if n.status == Status::Running {
                        n.elapsed = now().saturating_sub(n.started);
                        n.status = Status::Stopped;
                    }
                }
                m.error = Some("上次回复已中断。".into());
            }
        }
        if data.active.is_none()
            && !data.modes.contains_key(&data.agent)
            && !tools.iter().any(|t| t.id == data.agent && t.path.is_some())
        {
            if let Some(t) = tools
                .iter()
                .find(|t| matches!(t.id, Agent::Codex | Agent::Dsh) && t.path.is_some())
            {
                data.agent = t.id;
            }
        }
        if data.library.roles.is_empty()
            && data.library.flows.is_empty()
            && !data.library.initialized
        {
            data.library = Library::example(
                tools
                    .iter()
                    .find(|t| t.path.is_some())
                    .map(|t| t.id)
                    .unwrap_or(data.agent),
            );
        }
        Ok(Self {
            data,
            tools,
            catalogs: HashMap::new(),
            revision: 0,
            studio_opened: false,
            runs: HashMap::new(),
            completed: vec![],
            generation: 0,
            warning: None,
            maximized: false,
            restricted: false,
            file,
        })
    }
    fn agent_busy(&self, agent: Agent) -> bool {
        self.data.chats.iter().any(|chat| {
            self.runs.contains_key(&chat.id)
                && chat.workflow.as_ref().map_or(chat.agent == agent, |f| {
                    f.stages
                        .iter()
                        .any(|s| !s.control.local() && s.role.agent == agent)
                })
        })
    }
    pub fn set_mode(&mut self, agent: Agent, mode: Mode) -> Result<(), String> {
        if !matches!(agent, Agent::Codex | Agent::Dsh) {
            return Err("此智能体不支持切换接入方式。".into());
        }
        if self.agent_busy(agent) {
            return Err("该智能体正在执行任务，请等待任务结束再切换。".into());
        }
        let tool = self
            .tools
            .iter_mut()
            .find(|t| t.id == agent)
            .ok_or("智能体不存在。")?;
        if mode != Mode::Auto && !tool.resolve_mode(mode).is_some_and(|p| p.is_file()) {
            return Err("未找到所选入口，请重新检测本机智能体。".into());
        }
        let previous = tool.path.clone();
        tool.select_mode(mode);
        if previous != tool.path {
            self.catalogs.remove(&agent);
        }
        self.data.modes.insert(agent, mode);
        self.save();
        Ok(())
    }
    pub fn rescan(&mut self) {
        let mut tools = self.data.discover_tools();
        for tool in &mut tools {
            if let Some(old) = self.tools.iter().find(|t| t.id == tool.id) {
                if self.agent_busy(tool.id) {
                    // Later workflow stages must use the same runtime as earlier ones.
                    *tool = old.clone();
                } else if old.path != tool.path {
                    self.catalogs.remove(&tool.id);
                }
            }
        }
        self.tools = tools;
    }
    pub(crate) fn persist(&self, data: &Data) -> Result<(), String> {
        #[derive(Serialize)]
        struct History<'a> {
            #[serde(flatten)]
            data: &'a Data,
            archived_chats: &'a [Chat],
        }
        let tmp = self
            .file
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> std::io::Result<()> {
            let bytes = serde_json::to_vec(&History {
                data,
                archived_chats: &data.archived_chats,
            })
            .map_err(std::io::Error::other)?;
            let mut file = fs::File::create_new(&tmp)?;
            let written = file.write_all(&bytes).and_then(|_| file.sync_all());
            drop(file);
            let published = written.and_then(|_| fs::rename(&tmp, &self.file));
            if published.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            published
        })();
        result.map_err(|e| format!("保存对话失败：{e}"))
    }
    pub fn save(&mut self) {
        self.warning = self.persist(&self.data).err();
    }

    pub fn pin_chat(&mut self, id: &str, pinned: bool) -> Result<(), String> {
        let index = self
            .data
            .chats
            .iter()
            .position(|c| c.id == id)
            .ok_or("对话不存在。")?;
        let previous = self.data.chats[index].pinned;
        self.data.chats[index].pinned = pinned;
        if let Err(error) = self.persist(&self.data) {
            self.data.chats[index].pinned = previous;
            return Err(error);
        }
        self.warning = None;
        Ok(())
    }

    pub fn remove_project(
        &mut self,
        path: &Path,
        purge: bool,
        expected: usize,
    ) -> Result<(), String> {
        // Match the saved entry, even if the folder has been moved or deleted.
        let path = dunce::simplified(path);
        let index = self
            .data
            .projects
            .iter()
            .position(|p| same_project(&p.path, path))
            .ok_or("此项目已移除。")?;
        let mut count = 0;
        for chat in self
            .data
            .chats
            .iter()
            .filter(|c| same_project(&c.cwd, path))
        {
            if self.runs.contains_key(&chat.id) {
                return Err("此项目有任务正在运行，请先停止或等待完成。".into());
            }
            count += 1;
        }
        if purge && count != expected {
            return Err("项目对话数量已变化，请重新确认。".into());
        }

        // Publish no changes and discard no attachment copies until the save succeeds.
        let mut next = self.data.clone();
        next.projects.remove(index);
        if same_project(&next.cwd, path) {
            next.active = None;
            next.flow = None;
            next.cwd = next
                .projects
                .first()
                .map(|p| p.path.clone())
                .unwrap_or_default();
        }
        let mut files = Vec::new();
        let mut reviews = vec![];
        for chat in next.chats.extract_if(.., |c| same_project(&c.cwd, path)) {
            if purge {
                files.extend(chat.messages.into_iter().flat_map(|m| m.files));
                files.extend(chat.queue.into_iter().flat_map(|q| q.files));
                reviews.extend(chat.reviews);
            } else {
                next.archived_chats.push(chat);
            }
        }
        self.persist(&next)?;
        self.data = next;
        for r in reviews {
            r.discard(&self.file);
        }
        self.warning = None;
        if !files.is_empty() {
            self.remove_files(files);
        }
        Ok(())
    }
    pub fn access_for(&self, path: &Path) -> Result<Access, String> {
        let access = self
            .data
            .projects
            .iter()
            .find(|p| same_project(&p.path, path))
            .map(|p| p.access)
            .unwrap_or_default();
        if access == Access::WorkspaceWrite {
            validate_workspace(path)?;
        }
        Ok(access)
    }

    pub fn set_access(&mut self, path: &Path, access: Access) -> Result<(), String> {
        if self
            .data
            .chats
            .iter()
            .any(|c| same_project(&c.cwd, path) && self.runs.contains_key(&c.id))
        {
            return Err("此项目有任务正在运行，请结束后再修改权限。".into());
        }
        let project = self
            .data
            .projects
            .iter_mut()
            .find(|p| same_project(&p.path, path))
            .ok_or("找不到对应的项目。")?;
        if access == Access::WorkspaceWrite {
            check_write(&project.path)?;
        }
        project.access = access;
        self.save();
        Ok(())
    }

    pub fn selection(&self) -> Selection {
        let d = &self.data;
        d.chats
            .iter()
            .find(|c| Some(&c.id) == d.active.as_ref())
            .map(|c| &c.selection)
            .or_else(|| d.preferences.get(&d.agent))
            .cloned()
            .unwrap_or_default()
    }
    pub fn select(&mut self, selection: Selection) {
        let d = &mut self.data;
        if let Some(chat) = d
            .chats
            .iter_mut()
            .find(|c| Some(&c.id) == d.active.as_ref())
        {
            chat.selection = selection.clone();
        }
        d.preferences.insert(d.agent, selection);
    }
    /// Continue an ordinary chat with another agent. The visible messages stay;
    /// the next turn seeds the new agent's own native session with the transcript.
    pub fn switch_agent(&mut self, id: &str, agent: Agent) -> Result<(), String> {
        let selection = self
            .data
            .preferences
            .get(&agent)
            .cloned()
            .unwrap_or_default();
        let d = &mut self.data;
        let chat = d
            .chats
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("对话不存在。")?;
        if chat.workflow.is_some() {
            return Err("编排对话不能中途切换智能体，请新建对话。".into());
        }
        if chat.agent == agent {
            return Ok(());
        }
        let previous = chat.agent;
        for message in chat
            .messages
            .iter_mut()
            .filter(|m| m.role == "assistant" && m.agent.is_none())
        {
            message.agent = Some(previous);
        }
        chat.agent = agent;
        chat.session = None;
        chat.selection = selection;
        chat.handoff = true;
        d.agent = agent;
        d.flow = None;
        Ok(())
    }
    #[cfg(test)]
    pub fn begin(&mut self, pid: Option<u32>, text: &str) {
        self.begin_with(pid, text, vec![]);
    }
    #[cfg(test)]
    pub fn begin_with(
        &mut self,
        pid: Option<u32>,
        text: &str,
        files: Vec<crate::attachments::File>,
    ) -> String {
        self.begin_for(self.data.active.clone(), pid, text, files)
    }
    pub fn begin_for(
        &mut self,
        target: Option<String>,
        pid: Option<u32>,
        text: &str,
        files: Vec<crate::attachments::File>,
    ) -> String {
        let d = &mut self.data;
        let mut chat = if let Some(i) = d.chats.iter().position(|c| Some(&c.id) == target.as_ref())
        {
            d.chats.remove(i)
        } else {
            Chat {
                pinned: false,
                queue: vec![],
                hold: None,
                reviews: vec![],
                id: uuid::Uuid::new_v4().to_string(),
                cwd: d.cwd.clone(),
                title: text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(36)
                    .collect(),
                agent: d.agent,
                updated: 0,
                selection: d.preferences.get(&d.agent).cloned().unwrap_or_default(),
                handoff: false,
                workflow: None,
                session: None,
                messages: vec![],
            }
        };
        crate::tasks::remember(&mut d.projects, &chat.cwd, text);
        chat.messages.push(Message {
            nodes: vec![],
            progress: Default::default(),
            files,
            role: "user".into(),
            agent: None,
            text: text.into(),
            pending: false,
            error: None,
        });
        chat.messages.push(Message {
            nodes: vec![],
            progress: crate::stream::Progress {
                started: now(),
                ..Default::default()
            },
            files: vec![],
            role: "assistant".into(),
            agent: Some(chat.agent),
            text: String::new(),
            pending: true,
            error: None,
        });
        chat.updated = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        if target.is_none() {
            d.active = Some(chat.id.clone());
            d.flow = None;
        }
        let id = chat.id.clone();
        d.chats.insert(0, chat);
        self.start_run(&id, pid);
        id
    }
    pub fn available(&self, id: Option<&str>) -> Result<(), String> {
        if id.is_none() && self.data.cwd.as_os_str().is_empty() {
            return Err("请先添加项目文件夹。".into());
        }
        if id.is_some_and(|id| self.runs.contains_key(id)) {
            return Err("此对话正在执行，请等待或停止本轮。".into());
        }
        if self.runs.len() >= 4 {
            return Err("最多同时运行 4 个对话，请等待任一任务完成。".into());
        }
        Ok(())
    }
    pub fn start_run(&mut self, id: &str, pid: Option<u32>) {
        self.generation += 1;
        self.runs.insert(
            id.into(),
            Run {
                pid,
                generation: self.generation,
                status: "正在连接…".into(),
                ..Default::default()
            },
        );
    }
    pub fn current(&self, id: &str, generation: u64, index: Option<usize>, pid: u32) -> bool {
        self.runs.get(id).is_some_and(|r| {
            r.generation == generation
                && match index {
                    Some(i) => r.branches.get(&i) == Some(&pid),
                    None => r.pid == Some(pid),
                }
        })
    }
    pub fn running_chat(&mut self, id: &str) -> Option<&mut Chat> {
        self.runs.get(id)?;
        self.data.chats.iter_mut().find(|c| c.id == id)
    }
    pub fn finish(&mut self, id: &str, error: Option<String>) {
        let succeeded = error.is_none();
        if let Some(reply) = self.running_chat(id).and_then(|c| c.messages.last_mut()) {
            reply.pending = false;
            reply.progress.finish(now());
            reply.error = error;
        }
        if succeeded
            && let Some(chat) = self.data.chats.iter_mut().find(|c| c.id == id)
            && chat.session.is_some()
        {
            chat.handoff = false;
        }
        if let Some(run) = self.runs.remove(id) {
            if let Some(scan) = run.scan {
                self.finish_scan(id, scan);
            }
            if !succeeded && let Some(c) = self.data.chats.iter_mut().find(|c| c.id == id) {
                c.pause("上轮未完成");
            }
            self.completed.push(id.into());
        }
        self.save();
    }
    pub fn stop(&mut self, id: &str) {
        if let Some(run) = self.runs.get(id) {
            for pid in run.pid.into_iter().chain(run.branches.values().copied()) {
                agents::terminate(pid);
            }
            if let Some(reply) = self.running_chat(id).and_then(|c| c.messages.last_mut()) {
                for n in &mut reply.nodes {
                    if n.status == Status::Running {
                        n.elapsed = now().saturating_sub(n.started);
                        n.status = Status::Stopped;
                    }
                }
            }
            self.finish(id, Some("已停止生成。".into()));
        }
    }
    pub fn stop_all(&mut self) {
        for id in self.runs.keys().cloned().collect::<Vec<_>>() {
            self.stop(&id);
        }
    }
    pub fn choose_dir(&mut self, dir: &Path) {
        let project =
            Project::from_path(&dunce::canonicalize(dir).unwrap_or_else(|_| dir.to_owned()));
        let key = project.path.to_string_lossy().to_lowercase();
        if !self
            .data
            .projects
            .iter()
            .any(|known| known.path.to_string_lossy().to_lowercase() == key)
        {
            self.data.projects.push(project.clone());
            let restored = self
                .data
                .archived_chats
                .extract_if(.., |c| same_project(&c.cwd, &project.path));
            self.data.chats.extend(restored);
            self.data
                .chats
                .sort_by_key(|chat| std::cmp::Reverse(chat.updated));
        }
        self.data.cwd = project.path;
        self.data.active = None;
        self.data.flow = None;
    }
}

/// Build the first prompt for an agent that inherits a conversation from a previous
/// agent. Only public user/assistant text is carried over; tool output and reasoning
/// never enter the transcript. The newest messages win when the budget is tight.
pub fn handoff_prompt(messages: &[Message], next: &str) -> String {
    const LIMIT: usize = 32_000;
    let mut blocks: Vec<String> = Vec::new();
    let mut used = 0usize;
    let mut truncated = false;
    for message in messages.iter().rev() {
        if message.pending || message.text.trim().is_empty() {
            continue;
        }
        let who = match message.role.as_str() {
            "user" => "用户",
            "assistant" => "助手",
            _ => continue,
        };
        let header = format!("{who}：");
        let room = LIMIT.saturating_sub(used);
        let header_len = header.chars().count();
        if room <= header_len + 8 {
            truncated = true;
            break;
        }
        let text = message.text.trim();
        let length = text.chars().count();
        let budget = room - header_len;
        let block = if length <= budget {
            format!("{header}{text}")
        } else if blocks.is_empty() {
            let tail: String = text.chars().skip(length - budget + 1).collect();
            truncated = true;
            format!("{header}…{tail}")
        } else {
            truncated = true;
            break;
        };
        used += block.chars().count() + 2;
        blocks.push(block);
    }
    blocks.reverse();
    let mut prompt = String::from("【此前的对话记录");
    if truncated {
        prompt.push_str("（较早内容已省略）");
    }
    prompt.push_str("】\n");
    for block in blocks {
        prompt.push_str(&block);
        prompt.push_str("\n\n");
    }
    prompt.push_str("【以上是切换前由其他智能体参与的历史，请在此基础上继续回答】\n\n");
    prompt.push_str(next);
    prompt
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_last_project_archives_and_restores_without_write_grant() {
        let root = std::env::temp_dir().join(format!("tide-archive-{}", uuid::Uuid::new_v4()));
        let project = root.join("项目");
        fs::create_dir_all(&project).unwrap();
        let file = root.join("history.json");
        fs::write(project.join("source.txt"), "original").unwrap();
        let mut d = Desktop::load(file.clone(), project.clone()).unwrap();
        d.data.projects[0].access = Access::WorkspaceWrite;
        let id = d.begin_for(None, None, "保留对话", vec![]);
        d.running_chat(&id).unwrap().session = Some("restore".into());
        assert!(d.remove_project(&project, false, 1).is_err());
        assert!(d.remove_project(&project, true, 1).is_err());
        d.finish(&id, None);
        d.pin_chat(&id, true).unwrap();
        d.remove_project(&project, false, 1).unwrap();
        assert!(d.data.projects.is_empty() && d.data.chats.is_empty());
        assert!(d.data.active.is_none() && d.data.cwd.as_os_str().is_empty());
        assert!(d.available(None).is_err());
        assert!(!serde_json::to_string(&d).unwrap().contains("保留对话"));
        d.save();
        let mut reopened = Desktop::load(file.clone(), project.clone()).unwrap();
        assert!(reopened.data.projects.is_empty() && reopened.data.chats.is_empty());
        reopened.choose_dir(&project);
        reopened.choose_dir(&project);
        reopened.save();
        let mut restored = Desktop::load(file.clone(), project.clone()).unwrap();
        assert_eq!(restored.data.projects.len(), 1);
        assert_eq!(restored.data.projects[0].access, Access::ReadOnly);
        assert_eq!(restored.data.chats.len(), 1);
        assert_eq!(restored.data.chats[0].id, id);
        assert!(restored.data.chats[0].pinned);
        restored.pin_chat(&id, false).unwrap();
        assert!(!Desktop::load(file, project.clone()).unwrap().data.chats[0].pinned);
        assert_eq!(restored.data.chats[0].session.as_deref(), Some("restore"));
        assert!(restored.data.archived_chats.is_empty());
        assert_eq!(
            fs::read_to_string(project.join("source.txt")).unwrap(),
            "original"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_purge_is_scoped_atomic_and_preserves_shared_attachments() {
        let root = std::env::temp_dir().join(format!("tide-purge-{}", uuid::Uuid::new_v4()));
        let a = root.join("a");
        let b = a.join("nested");
        fs::create_dir_all(&b).unwrap();
        let file = root.join("history.json");
        let mut d = Desktop::load(file.clone(), a.clone()).unwrap();
        let files = d
            .prepare(
                ["shared", "private"]
                    .into_iter()
                    .map(|name| crate::attachments::Upload {
                        name: format!("{name}.txt"),
                        mime: "text/plain".into(),
                        data: name.into(),
                    })
                    .collect(),
                false,
            )
            .unwrap()
            .commit();
        let private = files[1].path(&d.attachment_dir()).unwrap();
        fs::write(a.join("private.txt"), "original").unwrap();
        let id = d.begin_for(None, None, "A", files.clone());
        d.finish(&id, None);
        d.choose_dir(&b);
        let nested = d.begin_for(None, None, "B", vec![files[0].clone()]);
        d.finish(&nested, None);
        d.remove_project(&b, false, 1).unwrap();
        assert!(same_project(&d.data.cwd, &a));
        d.file = root.join("missing").join("history.json");
        assert!(d.remove_project(&a, true, 1).is_err());
        assert!(private.exists() && d.data.chats.len() == 1 && d.data.projects.len() == 1);
        d.file = file.clone();
        assert!(d.remove_project(&a, true, 0).is_err());
        assert!(d.remove_project(&root, true, 1).is_err());
        d.remove_project(&a, true, 1).unwrap();
        assert!(!private.exists());
        assert_eq!(
            fs::read_to_string(a.join("private.txt")).unwrap(),
            "original"
        );
        let mut reopened = Desktop::load(file, root.clone()).unwrap();
        reopened.choose_dir(&a);
        assert!(reopened.data.chats.is_empty());
        reopened.choose_dir(&b);
        assert_eq!(reopened.data.chats[0].id, nested);
        assert_eq!(reopened.read_attachment(&files[0].id).unwrap(), "shared");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_inactive_project_can_be_removed_during_other_run() {
        let root = std::env::temp_dir().join(format!("tide-project-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("history.json");
        let mut d = Desktop::load(file.clone(), root.clone()).unwrap();
        let id = d.begin_for(None, None, "active", vec![]);
        d.data
            .projects
            .push(Project::from_path(&root.join("MISSING")));
        d.remove_project(&root.join("missing"), false, 0).unwrap();
        assert_eq!(d.data.active.as_ref(), Some(&id));
        assert!(d.runs.contains_key(&id));
        d.finish(&id, None);
        assert_eq!(
            Desktop::load(file, root.clone())
                .unwrap()
                .data
                .projects
                .len(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn modes_are_per_agent_persist_across_scan_and_do_not_reset_sessions() {
        let file = std::env::temp_dir().join(format!("tide-modes-{}.json", uuid::Uuid::new_v4()));
        let cwd = std::env::temp_dir();
        let mut desk = Desktop::load(file.clone(), cwd.clone()).unwrap();
        desk.data.agent = Agent::Codex;
        let id = desk.begin_for(None, None, "test", vec![]);
        desk.running_chat(&id).unwrap().session = Some("session".into());
        assert!(desk.set_mode(Agent::Codex, Mode::Auto).is_err());
        desk.set_mode(Agent::Dsh, Mode::Auto).unwrap();
        desk.finish(&id, None);
        let tool = desk
            .tools
            .iter_mut()
            .find(|t| t.id == Agent::Codex)
            .unwrap();
        tool.cli = Some(file.clone());
        tool.chat = None;
        tool.path = None;
        desk.catalogs.insert(Agent::Codex, Catalog::default());
        assert!(desk.set_mode(Agent::Codex, Mode::Chat).is_err());
        desk.set_mode(Agent::Codex, Mode::Cli).unwrap();
        assert!(!desk.catalogs.contains_key(&Agent::Codex));
        desk.rescan();
        let restored = Desktop::load(file.clone(), cwd).unwrap();
        for state in [&desk, &restored] {
            assert_eq!(state.data.modes[&Agent::Codex], Mode::Cli);
            assert_eq!(state.data.modes[&Agent::Dsh], Mode::Auto);
            let tool = state.tools.iter().find(|t| t.id == Agent::Codex).unwrap();
            assert_eq!(tool.path, tool.cli);
            assert_eq!(state.data.chats[0].session.as_deref(), Some("session"));
        }
        fs::remove_file(file).unwrap();
    }
    #[test]
    fn check_write_uses_a_private_temporary_file_and_never_replaces_files() {
        let root = std::env::temp_dir().join(format!("tide-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let keep = root.join(".tide-write.tmp");
        fs::write(&keep, "existing").unwrap();
        check_write(&root).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(&keep).unwrap(), "existing");
        assert!(check_write(&keep).is_err());
        fs::remove_file(keep).unwrap();
        fs::remove_dir(&root).unwrap();
        assert!(check_write(&root).is_err());
    }

    #[test]
    #[ignore = "Explicitly authorized directory only; creates a delete-on-close probe"]
    fn local_workspace_probe() {
        let path = PathBuf::from(std::env::var_os("TIDE_TEST_WORKSPACE").unwrap());
        eprintln!(
            "Windows restricted: {}",
            crate::storage::low_integrity().unwrap()
        );
        check_write(&path).unwrap();
    }

    #[test]
    fn project_grants_are_scoped_persisted_and_locked_while_running() {
        let root = std::env::temp_dir().join(format!("tide-access-{}", uuid::Uuid::new_v4()));
        let file = root.join("state.json");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let old = serde_json::json!({"cwd":a,"projects":[{"name":"a","path":a}],"chats":[],"agent":"codex"});
        fs::write(&file, old.to_string()).unwrap();
        let mut desk = Desktop::load(file.clone(), a.clone()).unwrap();
        assert_eq!(desk.access_for(&a).unwrap(), Access::ReadOnly);
        assert!(desk.set_access(&b, Access::WorkspaceWrite).is_err());
        desk.set_access(&a, Access::WorkspaceWrite).unwrap();
        let mut desk = Desktop::load(file.clone(), a.clone()).unwrap();
        let id = desk.begin_for(None, None, "hello", vec![]);
        desk.choose_dir(&b);
        assert_eq!(desk.access_for(&a).unwrap(), Access::WorkspaceWrite);
        assert_eq!(desk.access_for(&b).unwrap(), Access::ReadOnly);
        assert!(desk.set_access(&a, Access::ReadOnly).is_err());
        desk.finish(&id, None);
        desk.set_access(&a, Access::ReadOnly).unwrap();
        let desk = Desktop::load(file, b).unwrap();
        assert_eq!(desk.access_for(&a).unwrap(), Access::ReadOnly);
        assert!(serde_json::from_str::<Access>(r#""danger-full-access""#).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn utf8_bom_history_preserves_chat_and_reopens_after_save() {
        let file = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let record = serde_json::json!({
            "agent":"dsh","cwd":"D:/project","active":"a",
            "chats":[{"id":"a","cwd":"D:/project","title":"旧记录","updated":1,
                "agent":"dsh","session":"s","messages":[
                    {"role":"user","text":"你好\u{feff}，世界","pending":false}
                ]}]
        });
        let original = format!("\u{feff}{record}\r\n");
        fs::write(&file, &original).unwrap();
        let mut desk = Desktop::load(file.clone(), PathBuf::new()).unwrap();
        assert_eq!(desk.data.active.as_deref(), Some("a"));
        assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
        desk.save();
        assert!(desk.warning.is_none());
        assert_eq!(fs::read(&file).unwrap()[0], b'{');
        let loaded = Desktop::load(file.clone(), PathBuf::new()).unwrap();
        assert_eq!(loaded.data.chats[0].session.as_deref(), Some("s"));
        assert_eq!(loaded.data.chats[0].messages[0].text, "你好\u{feff}，世界");
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn invalid_history_is_never_reset_to_an_empty_database() {
        let file = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        for bytes in ["", "\u{feff}", "\u{feff}{", "garbage"] {
            fs::write(&file, bytes).unwrap();
            assert!(Desktop::load(file.clone(), PathBuf::new()).is_err());
            assert_eq!(fs::read(&file).unwrap(), bytes.as_bytes());
        }
        fs::remove_file(file).unwrap();
    }
    #[test]
    fn groups_legacy_chats_with_verbatim_windows_project_paths() {
        let file = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let old = serde_json::json!({
            "agent":"codex","cwd":r"D:\project\md",
            "projects":[{"name":"MD","path":r"\\?\D:\project\MD"},{"name":"md","path":r"D:\project\md"}],
            "chats":[{"id":"a","agent":"codex","cwd":r"D:\project\md","title":"old","updated":1,"messages":[]}]
        });
        fs::write(&file, old.to_string()).unwrap();
        let desk = Desktop::load(file.clone(), PathBuf::new()).unwrap();
        assert_eq!(desk.data.projects.len(), 1);
        assert_eq!(
            desk.data.projects[0].path.to_string_lossy().to_lowercase(),
            desk.data.chats[0].cwd.to_string_lossy().to_lowercase()
        );
        fs::remove_file(file).unwrap();
    }
    #[test]
    fn previous_format_and_per_chat_preferences() {
        let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let cwd = std::env::temp_dir();
        let previous = serde_json::json!({"agent":"codex","cwd":cwd,"active":"a","chats":[
            {"id":"a","agent":"codex","cwd":cwd,"title":"old","updated":100,"session":"s","messages":[]}
        ]});
        fs::write(&path, previous.to_string()).unwrap();
        let mut desk = Desktop::load(path.clone(), cwd.clone()).unwrap();
        assert_eq!(desk.selection(), Selection::default());
        let choice = Selection {
            model: Some("test".into()),
            effort: Some("high".into()),
        };
        desk.select(choice.clone());
        desk.data.active = None;
        desk.begin(Some(1), "new chat");
        assert_eq!(desk.selection(), choice);
        desk.select(Selection::default());
        desk.finish(&desk.data.active.clone().unwrap(), None);
        let mut loaded = Desktop::load(path.clone(), cwd).unwrap();
        assert_eq!(loaded.selection(), Selection::default());
        loaded.data.active = Some("a".into());
        assert_eq!(loaded.selection(), choice);
        assert_eq!(loaded.data.chats[1].session.as_deref(), Some("s"));
        loaded.data.active = None;
        loaded.data.agent = Agent::Claude;
        assert_eq!(loaded.selection(), Selection::default());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn reloads_session_and_handles_interruption() {
        let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let mut app = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        app.begin(Some(10), "你好");
        app.running_chat(&app.data.active.clone().unwrap())
            .unwrap()
            .session = Some("test-id".into());
        app.save();
        let loaded = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        let chat = &loaded.data.chats[0];
        assert_eq!(Some(&chat.id), loaded.data.active.as_ref());
        assert_eq!(chat.session.as_deref(), Some("test-id"));
        assert!(!chat.messages[1].pending);
        assert_eq!(chat.messages[0].text, "你好");
        fs::remove_file(path).unwrap();
    }
    fn say(role: &str, text: &str) -> Message {
        Message {
            files: vec![],
            progress: Default::default(),
            role: role.into(),
            agent: None,
            nodes: vec![],
            text: text.into(),
            pending: false,
            error: None,
        }
    }
    #[test]
    fn switching_agent_keeps_the_chat_and_hands_off_history() {
        let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let cwd = std::env::temp_dir();
        let mut desk = Desktop::load(path.clone(), cwd.clone()).unwrap();
        let choice = Selection {
            model: Some("workbuddy/minimax-m3.1-flash".into()),
            effort: None,
        };
        desk.data.preferences.insert(Agent::Dsh, choice.clone());
        desk.begin(Some(7), "first question");
        let id = desk.data.active.clone().unwrap();
        {
            let chat = desk.running_chat(&id).unwrap();
            chat.session = Some("native-1".into());
            chat.messages.last_mut().unwrap().text = "first answer".into();
        }
        desk.finish(&id, None);
        assert!(!desk.data.chats.iter().find(|c| c.id == id).unwrap().handoff);

        desk.switch_agent(&id, Agent::Dsh).unwrap();
        let chat = desk.data.chats.iter().find(|c| c.id == id).unwrap();
        assert_eq!(desk.data.active.as_deref(), Some(id.as_str()));
        assert_eq!(chat.agent, Agent::Dsh);
        assert_eq!(chat.session, None);
        assert_eq!(chat.selection, choice);
        assert!(chat.handoff);
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0].text, "first question");
        assert_eq!(chat.messages[1].text, "first answer");
        assert_eq!(chat.messages[0].agent, None);
        assert_eq!(chat.messages[1].agent, Some(Agent::Codex));
        assert_eq!(desk.data.agent, Agent::Dsh);
        desk.save();

        let mut loaded = Desktop::load(path.clone(), cwd).unwrap();
        let chat = loaded.data.chats.iter().find(|c| c.id == id).unwrap();
        assert!(chat.handoff);
        assert_eq!(chat.agent, Agent::Dsh);
        assert_eq!(chat.messages[1].agent, Some(Agent::Codex));
        // Selecting the agent that already owns the chat changes nothing.
        loaded.switch_agent(&id, Agent::Dsh).unwrap();
        assert!(
            loaded
                .data
                .chats
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .handoff
        );
        assert_eq!(loaded.data.active.as_deref(), Some(id.as_str()));
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn workflow_chat_cannot_switch_agent_in_place() {
        let path = std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let mut desk = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        desk.begin(Some(8), "run a flow");
        let id = desk.data.active.clone().unwrap();
        desk.running_chat(&id).unwrap().workflow = Some(Snapshot {
            id: "flow".into(),
            name: "流程".into(),
            stages: vec![],
            context_mode: Default::default(),
        });
        desk.finish(&id, None);
        assert!(desk.switch_agent(&id, Agent::Dsh).is_err());
        let chat = desk.data.chats.iter().find(|c| c.id == id).unwrap();
        assert_eq!(chat.agent, Agent::Codex);
        assert!(chat.workflow.is_some());
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn handoff_prompt_keeps_recent_public_turns_within_budget() {
        let messages = vec![
            say("user", "第一问"),
            say("assistant", "第一答"),
            say("assistant", ""),
            say("user", "第二问"),
        ];
        let prompt = handoff_prompt(&messages, "新问题");
        assert!(prompt.contains("用户：第一问"));
        assert!(prompt.contains("助手：第一答"));
        assert!(prompt.contains("用户：第二问"));
        assert!(prompt.ends_with("新问题"));
        assert!(!prompt.contains("助手：\n"));
        assert!(!prompt.contains("较早内容已省略"));

        let old = "旧".repeat(40_000);
        let recent = "新".repeat(40_000);
        let prompt = handoff_prompt(&[say("assistant", &old), say("user", &recent)], "后续问题");
        assert!(prompt.contains("较早内容已省略"));
        assert!(!prompt.contains("旧旧旧旧"));
        assert!(prompt.contains(&"新".repeat(1_000)));
        assert!(prompt.ends_with("后续问题"));
        assert!(prompt.chars().count() < 33_000);
    }
}
