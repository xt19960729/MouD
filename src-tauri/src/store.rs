use crate::agents::{self, Agent, Tool};
use crate::catalog::{Catalog, Selection};
use crate::workflow::{self, Library, NodeResult, Snapshot, Status};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::{
    fs,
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
    #[serde(default)]
    pub nodes: Vec<NodeResult>,
    pub text: String,
    pub pending: bool,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Chat {
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub updated: u128,
    pub agent: Agent,
    #[serde(default)]
    pub selection: Selection,
    #[serde(default)]
    pub workflow: Option<Snapshot>,
    pub session: Option<String>,
    pub messages: Vec<Message>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Data {
    pub cwd: PathBuf,
    pub agent: Agent,
    pub active: Option<String>,
    #[serde(default)]
    pub flow: Option<String>,
    #[serde(default)]
    pub preferences: HashMap<Agent, Selection>,
    #[serde(default)]
    pub library: Library,
    pub chats: Vec<Chat>,
}
#[derive(Serialize, Clone)]
pub struct Desktop {
    #[serde(flatten)]
    pub data: Data,
    pub tools: Vec<Tool>,
    pub catalogs: HashMap<Agent, Catalog>,
    #[serde(skip)]
    pub revision: u64,
    #[serde(skip)]
    pub studio_opened: bool,
    pub running: Option<String>,
    pub status: String,
    pub warning: Option<String>,
    pub maximized: bool,
    #[serde(skip)]
    pub pid: Option<u32>,
    #[serde(skip)]
    pub branches: HashMap<usize, u32>,
    #[serde(skip)]
    pub generation: u64,
    #[serde(skip)]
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
        let tools = agents::discover();
        let mut data: Data = if file.exists() {
            serde_json::from_slice(&fs::read(&file)?)?
        } else {
            Data {
                cwd,
                agent: Agent::Codex,
                active: None,
                flow: None,
                preferences: HashMap::new(),
                library: Library::default(),
                chats: vec![],
            }
        };
        workflow::migrate_library(&mut data.library);
        for c in &mut data.chats {
            workflow::migrate_chat(c);
            if let Some(m) = c.messages.last_mut().filter(|m| m.pending) {
                m.pending = false;
                m.progress.finish(now());
                for n in &mut m.nodes {
                    if n.status == Status::Running {
                        n.status = Status::Stopped;
                    }
                }
                m.error = Some("上次回复已中断。".into());
            }
        }
        if data.active.is_none() && !tools.iter().any(|t| t.id == data.agent && t.path.is_some()) {
            if let Some(t) = tools.iter().find(|t| t.path.is_some()) {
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
            running: None,
            pid: None,
            branches: HashMap::new(),
            generation: 0,
            status: String::new(),
            warning: None,
            maximized: false,
            file,
        })
    }
    pub fn save(&mut self) {
        let tmp = self.file.with_extension("tmp");
        let result = serde_json::to_vec(&self.data)
            .map_err(std::io::Error::other)
            .and_then(|bytes| fs::write(&tmp, bytes))
            .and_then(|_| fs::rename(tmp, &self.file));
        self.warning = result.err().map(|e| format!("保存对话失败：{e}"));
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
    #[cfg(test)]
    pub fn begin(&mut self, pid: Option<u32>, text: &str) {
        self.begin_with(pid, text, vec![])
    }
    pub fn begin_with(
        &mut self,
        pid: Option<u32>,
        text: &str,
        files: Vec<crate::attachments::File>,
    ) {
        self.generation += 1;
        let d = &mut self.data;
        let mut chat = if let Some(i) = d
            .chats
            .iter()
            .position(|c| Some(&c.id) == d.active.as_ref())
        {
            d.chats.remove(i)
        } else {
            Chat {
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
                workflow: None,
                session: None,
                messages: vec![],
            }
        };
        chat.messages.push(Message {
            nodes: vec![],
            progress: Default::default(),
            files,
            role: "user".into(),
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
            text: String::new(),
            pending: true,
            error: None,
        });
        chat.updated = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        d.active = Some(chat.id.clone());
        self.running = Some(chat.id.clone());
        self.pid = pid;
        d.flow = None;
        self.status = "正在连接…".into();
        d.chats.insert(0, chat);
    }
    pub fn running_chat(&mut self) -> Option<&mut Chat> {
        let id = self.running.as_ref()?;
        self.data.chats.iter_mut().find(|c| &c.id == id)
    }
    pub fn finish(&mut self, error: Option<String>) {
        if let Some(reply) = self.running_chat().and_then(|c| c.messages.last_mut()) {
            reply.pending = false;
            reply.progress.finish(now());
            reply.error = error;
        }
        self.pid = None;
        self.running = None;
        self.status.clear();
        self.save();
    }
    pub fn stop(&mut self) {
        if self.running.is_some() {
            for pid in self
                .pid
                .take()
                .into_iter()
                .chain(self.branches.drain().map(|(_, pid)| pid))
            {
                agents::terminate(pid);
            }
            if let Some(reply) = self.running_chat().and_then(|c| c.messages.last_mut()) {
                for n in &mut reply.nodes {
                    if n.status == Status::Running {
                        n.status = Status::Stopped;
                    }
                }
            }
            self.finish(Some("已停止生成。".into()));
        }
    }
    pub fn choose_dir(&mut self, dir: &Path) {
        if self.data.cwd != dir {
            self.data.cwd = dir.to_owned();
            self.data.active = None;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
        desk.finish(None);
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
        app.running_chat().unwrap().session = Some("test-id".into());
        app.save();
        let loaded = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        let chat = &loaded.data.chats[0];
        assert_eq!(Some(&chat.id), loaded.data.active.as_ref());
        assert_eq!(chat.session.as_deref(), Some("test-id"));
        assert!(!chat.messages[1].pending);
        assert_eq!(chat.messages[0].text, "你好");
        fs::remove_file(path).unwrap();
    }
}
