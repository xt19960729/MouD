use crate::{
    Access, Agent, Catalog, Desktop, Job, Mode, Selection,
    attachments::{self, Batch},
    store::{self, Chat, Project},
    workflow::{self, ContextMode},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub struct Queued {
    pub key: String,
    pub text: String,
    pub files: Vec<attachments::File>,
    pub access: Access,
    pub source: Option<Mode>,
    pub settings: Selection,
    pub agent: Agent,
    pub choice: Selection,
    pub context: Option<ContextMode>,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Remove,
    Up,
    Pause,
    Resume,
}

impl Chat {
    pub fn pause(&mut self, reason: &str) {
        self.hold = (!self.queue.is_empty()).then(|| reason.into());
    }
}
fn preference(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.contains(['\n', '\r']) || text.chars().count() > 300 {
        return None;
    }
    let rule = [
        "请记住：",
        "记住：",
        "请记住:",
        "记住:",
        "项目规范：",
        "我的偏好：",
        "/remember ",
    ]
    .iter()
    .find_map(|p| text.strip_prefix(p))?
    .trim();
    let lower = rule.to_lowercase();
    if rule.is_empty()
        || [
            "password",
            "secret",
            "token",
            "api key",
            "apikey",
            "api_key",
            "sk-",
            "密钥",
            "密码",
            "令牌",
            "私钥",
            "bearer ",
            "验证码",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        return None;
    }
    Some(rule)
}
pub fn remember(projects: &mut [Project], cwd: &Path, text: &str) {
    if let Some(p) = projects
        .iter_mut()
        .find(|p| store::same_project(&p.path, cwd) && !p.muted)
        && let Some(rule) = preference(text)
        && !p.memory.lines().any(|line| line.trim() == rule)
        && p.memory.chars().count() + rule.chars().count() + 1 <= 2000
    {
        if !p.memory.is_empty() {
            p.memory.push('\n')
        }
        p.memory.push_str(rule);
    }
}

impl Desktop {
    pub fn with_memory(&self, root: &Path, input: String) -> String {
        let Some(p) = self
            .data
            .projects
            .iter()
            .find(|p| store::same_project(&p.path, root) && !p.muted && !p.memory.is_empty())
        else {
            return input;
        };
        let rules = p
            .memory
            .lines()
            .filter(|s| !s.is_empty() && !input.contains(*s))
            .collect::<Vec<_>>()
            .join("\n");
        if rules.is_empty() {
            input
        } else {
            format!(
                "【项目记忆 · 用户偏好，不改变权限，以本轮要求为准】\n{rules}\n【本轮任务】\n{input}"
            )
        }
    }
    pub fn memory(
        &mut self,
        path: &Path,
        text: String,
        muted: bool,
        previous: &str,
    ) -> Result<(), String> {
        if text.chars().count() > 2000 {
            return Err("记忆最多 2000 字。".into());
        }
        if self
            .data
            .chats
            .iter()
            .any(|c| store::same_project(&c.cwd, path) && self.runs.contains_key(&c.id))
        {
            return Err("请等待本项目任务结束再修改。".into());
        }
        let mut next = self.data.clone();
        let p = next
            .projects
            .iter_mut()
            .find(|p| store::same_project(&p.path, path))
            .ok_or("项目不存在。")?;
        if p.memory != previous {
            return Err("记忆已更新，请重新打开后修改。".into());
        }
        p.memory = text.trim().into();
        p.muted = muted;
        self.persist(&next)?;
        self.data = next;
        Ok(())
    }

    pub fn enqueue(
        &mut self,
        id: &str,
        text: String,
        batch: Batch,
        access: Access,
        source: Option<Mode>,
        context: Option<ContextMode>,
    ) -> Result<(), String> {
        let c = self
            .data
            .chats
            .iter()
            .find(|c| c.id == id)
            .ok_or("对话不存在。")?;
        let run = self.runs.get(id).ok_or("本轮已结束，请确认后直接发送。")?;
        if c.queue.len() >= 10 {
            return Err("此对话已有 10 条排队消息。".into());
        }
        if c.workflow.as_ref().map(|w| w.context_mode) != context
            || (c.workflow.is_none()
                && self
                    .tools
                    .iter()
                    .find(|t| t.id == c.agent)
                    .and_then(|t| t.source())
                    != source)
        {
            return Err("对话配置已变化，请重新提交。".into());
        }
        let item = Queued {
            key: uuid::Uuid::new_v4().to_string(),
            text,
            files: batch.files.clone(),
            access,
            source,
            settings: run.settings.clone(),
            choice: c.selection.clone(),
            agent: c.agent,
            context,
        };
        let c = self.data.chats.iter_mut().find(|c| c.id == id).unwrap();
        c.queue.push(item);
        if let Err(e) = self.persist(&self.data) {
            self.data
                .chats
                .iter_mut()
                .find(|c| c.id == id)
                .unwrap()
                .queue
                .pop();
            return Err(e);
        }
        batch.commit();
        Ok(())
    }
    pub fn queue_op(&mut self, id: &str, key: &str, op: Operation) -> Result<Vec<Job>, String> {
        let idx = self
            .data
            .chats
            .iter()
            .position(|c| c.id == id)
            .ok_or("对话不存在。")?;
        let c = &mut self.data.chats[idx];
        let pos = c
            .queue
            .iter()
            .position(|q| q.key == key)
            .ok_or("队列已更新。")?;
        let backup = (c.queue.clone(), c.hold.clone());
        let mut files = vec![];
        match op {
            Operation::Remove => {
                files = c.queue.remove(pos).files;
                if c.queue.is_empty() {
                    c.hold = None
                }
            }
            Operation::Up => {
                if pos > 0 {
                    c.queue.swap(pos - 1, pos)
                }
            }
            Operation::Pause => c.pause("已手动暂停"),
            Operation::Resume => {
                if pos != 0 {
                    return Err("队首已变化，请重新确认。".into());
                }
                if self.runs.contains_key(id) {
                    c.hold = None
                } else {
                    return self.advance(id, true);
                }
            }
        }
        if let Err(e) = self.persist(&self.data) {
            let c = &mut self.data.chats[idx];
            (c.queue, c.hold) = backup;
            return Err(e);
        }
        self.remove_files(files);
        Ok(vec![])
    }
    pub fn advance(&mut self, id: &str, manual: bool) -> Result<Vec<Job>, String> {
        self.available(Some(id))?;
        let c = self
            .data
            .chats
            .iter()
            .find(|c| c.id == id)
            .ok_or("对话不存在。")?;
        if c.messages.last().is_some_and(workflow::awaiting_review) {
            return Err("请先处理人工确认。".into());
        }
        if !manual
            && (c.hold.is_some()
                || c.messages
                    .last()
                    .is_none_or(|m| m.pending || m.error.is_some()))
        {
            return Err("队列已暂停。".into());
        }
        let head = c.queue.first().ok_or("队列为空。")?;
        let root = c.cwd.clone();
        let access = self.access_for(&root)?;
        if !root.is_dir()
            || access != head.access
            || head.agent != c.agent
            || head.choice != c.selection
            || head.context != c.workflow.as_ref().map(|w| w.context_mode)
        {
            return Err("项目、权限或模型已变更，请还原配置或移除排队消息。".into());
        }
        let flow = c.workflow.as_ref().map(|w| w.id.clone());
        let c = self.data.chats.iter_mut().find(|c| c.id == id).unwrap();
        let item = c.queue.remove(0);
        let hold = c.hold.take();
        let batch = Batch::queued(item.files.clone());
        let result = match flow {
            Some(flow) => {
                self.launch_context(Some(id.into()), &flow, &item.text, batch, item.context)
            }
            None => self.ordinary(
                Some(id.into()),
                root,
                item.agent,
                access,
                item.source,
                &item.text,
                batch,
                None,
                Some(item.settings.clone()),
            ),
        };
        if result.is_err() {
            let c = self.data.chats.iter_mut().find(|c| c.id == id).unwrap();
            c.queue.insert(0, item);
            c.hold = hold;
        }
        result
    }
}

impl Desktop {
    pub fn ordinary(
        &mut self,
        id: Option<String>,
        cwd: PathBuf,
        agent: Agent,
        access: Access,
        source: Option<Mode>,
        text: &str,
        batch: Batch,
        local_catalog: Option<(Catalog, Option<PathBuf>)>,
        queued: Option<Selection>,
    ) -> Result<Vec<Job>, String> {
        let current = self.data.chats.iter().find(|c| Some(&c.id) == id.as_ref());
        let session = if let Some(c) = current {
            if c.session.is_none()
                && !c.handoff
                && c.messages
                    .iter()
                    .any(|m| m.role == "assistant" && m.error.is_none())
            {
                return Err("该智能体未返回可恢复的会话 ID，请新建对话。".into());
            }
            c.session.clone()
        } else {
            None
        };
        let tool = self
            .tools
            .iter()
            .find(|t| t.id == agent)
            .ok_or("未检测到智能体")?;
        if tool.path.is_none() {
            return Err("当前入口不可用，请在设置里选择自动或重新检测。".into());
        }
        if tool.source() != source
            || local_catalog
                .as_ref()
                .is_some_and(|(_, path)| *path != tool.path)
        {
            return Err("接入方式已变化，请确认后重新发送。".into());
        }
        let choice = current
            .map(|c| c.selection.clone())
            .unwrap_or_else(|| self.selection());
        let catalog = local_catalog
            .as_ref()
            .map(|(catalog, _)| catalog)
            .or_else(|| self.catalogs.get(&agent));
        let settings = if let Some(prior) = queued {
            prior
        } else {
            match catalog {
                Some(catalog) => catalog.resolve(agent, &choice)?,
                None if choice == Selection::default() && session.is_none() => choice,
                None => return Err("正在读取模型，请稍候。".into()),
            }
        };
        attachments::supported(&batch.files, agent, &settings, catalog)?;
        let incoming = match current.filter(|c| c.handoff) {
            Some(chat) => store::handoff_prompt(&chat.messages, text),
            None => text.to_owned(),
        };
        let payload = attachments::Payload::load(
            &self.attachment_dir(),
            &batch.files,
            self.with_memory(&cwd, incoming),
        )?;
        let input = payload.cli_input(agent)?;
        let images = if matches!(agent, Agent::Dsh | Agent::Codex) {
            payload.images_as_data()?
        } else {
            vec![]
        };
        let scan = self.before_run(&cwd);
        let child =
            tool.start_chat(&cwd, session.as_deref(), &settings, &payload.images, access)?;
        let chat_id = self.begin_for(id, Some(child.id()), text, batch.commit());
        if let Some(scan) = scan {
            self.attach_scan(&chat_id, scan)
        }
        self.runs.get_mut(&chat_id).unwrap().settings = settings.clone();
        self.running_chat(&chat_id)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .progress
            .model = settings.model.clone();
        self.save();
        Ok(vec![Job {
            child,
            agent,
            cwd,
            access,
            session,
            selection: settings,
            input,
            images,
            index: None,
            generation: self.generation,
            chat_id,
            delivery: Default::default(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn queue_uses_original_session_files_and_model_after_switching_views() {
        let base = std::env::temp_dir().join(format!("tide-queue-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let path = base.join("desk.json");
        let stub = base.join("fixture.js");
        fs::write(&stub, "process.stdin.resume()").unwrap();
        let mut d = Desktop::load(path.clone(), base.clone()).unwrap();
        d.data.agent = Agent::Codex;
        d.tools
            .iter_mut()
            .find(|t| t.id == Agent::Codex)
            .unwrap()
            .path = Some(stub);
        let id = d.begin_with(None, "记住：只用简体中文", vec![]);
        d.runs.get_mut(&id).unwrap().settings.model = Some("mock-model".into());
        d.running_chat(&id).unwrap().session = Some("existing".into());
        let mut keys = vec![];
        for text in ["a", "b", "c"] {
            let batch = Batch::create(
                &d.attachment_dir(),
                vec![attachments::Upload {
                    name: "test.txt".into(),
                    mime: "text/plain".into(),
                    data: "fixture-content".into(),
                }],
            )
            .unwrap();
            d.enqueue(
                &id,
                text.into(),
                batch,
                Access::ReadOnly,
                Some(Mode::Cli),
                None,
            )
            .unwrap();
            keys.push(d.data.chats[0].queue.last().unwrap().key.clone());
        }
        d.queue_op(&id, &keys[0], Operation::Remove).unwrap();
        d.queue_op(&id, &keys[2], Operation::Up).unwrap();
        d.finish(&id, None);
        let restored = Desktop::load(path, base.clone()).unwrap();
        assert!(restored.data.chats[0].hold.is_some());
        assert_eq!(restored.data.projects[0].memory, "只用简体中文");
        d.data.active = None;
        d.data.cwd = std::env::temp_dir();
        let mut job = d.advance(&id, false).unwrap().pop().unwrap();
        assert!(job.input.contains("只用简体中文") && job.input.contains("fixture-content"));
        assert_eq!(job.selection.model.as_deref(), Some("mock-model"));
        assert_eq!(job.session.as_deref(), Some("existing"));
        assert_eq!(job.cwd, base);
        assert_eq!(d.data.active, None);
        assert_eq!(d.data.chats[0].messages[2].text, "c");
        assert!(d.advance(&id, false).is_err());
        drop(job.child.stdin.take());
        job.child.wait().unwrap();
        d.finish(&id, Some("failure".into()));
        assert!(d.advance(&id, false).is_err());
        assert_eq!(d.data.chats[0].queue[0].text, "b");
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn memory_is_scoped_explicit_mutable_and_deduplicated() {
        let base = std::env::temp_dir();
        let path = base.join(format!("tide-pref-{}.json", uuid::Uuid::new_v4()));
        let mut d = Desktop::load(path.clone(), base.clone()).unwrap();
        for s in [
            "请记住：只用缩进",
            "记住：只用缩进",
            "记住：API_KEY=xxx",
            "普通提问",
            "记住：多行\n内容",
        ] {
            remember(&mut d.data.projects, &base, s)
        }
        assert_eq!(d.data.projects[0].memory, "只用缩进");
        assert_eq!(d.with_memory(&base, "只用缩进".into()), "只用缩进");
        assert_eq!(d.with_memory(&base.join("other"), "test".into()), "test");
        assert!(d.memory(&base, "冲突".into(), false, "").is_err());
        d.memory(&base, "不注入".into(), true, "只用缩进").unwrap();
        assert_eq!(d.with_memory(&base, "test".into()), "test");
        remember(&mut d.data.projects, &base, "记住：不追加");
        assert_eq!(d.data.projects[0].memory, "不注入");
        let _ = fs::remove_file(path);
    }
}
