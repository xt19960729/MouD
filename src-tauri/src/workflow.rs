use crate::{
    agents::Agent,
    attachments::{self, Batch, Payload},
    catalog::Selection,
    store::{Chat, Desktop, Message, now},
};
#[path = "context.rs"]
mod context;
pub use context::Delivery;
#[path = "routing.rs"]
mod routing;
use routing::{Attempt, Control};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, process::Child};

#[derive(Clone, Serialize, Deserialize)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub agent: Agent,
    pub selection: Selection,
    pub duty: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Step<T = String> {
    pub role: T,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    pub note: String,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub control: Control,
    #[serde(default)]
    pub include_question: bool,
    #[serde(default)]
    pub include_ancestors: bool,
    #[serde(default)]
    pub include_history: bool,
    #[serde(default)]
    pub include_attachments: bool,
    #[serde(default)]
    pub exclude_history: bool,
    #[serde(default)]
    pub exclude_attachments: bool,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextMode {
    #[default]
    Economy,
    Smart,
    Balanced,
    Full,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Flow {
    pub id: String,
    pub name: String,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub context_mode: ContextMode,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Library {
    pub initialized: bool,
    pub roles: Vec<Role>,
    pub flows: Vec<Flow>,
}

// A run owns its instructions and resolved CLI settings, independently of later library edits.
type Stage = Step<Role>;
#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub name: String,
    pub stages: Vec<Stage>,
    #[serde(default)]
    pub context_mode: ContextMode,
}
pub struct Job {
    pub access: crate::agents::Access,
    pub chat_id: String,
    pub child: Child,
    pub agent: Agent,
    pub cwd: std::path::PathBuf,
    pub session: Option<String>,
    pub selection: Selection,
    pub input: String,
    pub images: Vec<(String, String)>,
    pub index: Option<usize>,
    pub generation: u64,
    pub delivery: Delivery,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Waiting,
    Running,
    Review,
    Done,
    Failed,
    Stopped,
    Skipped,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeResult {
    pub decision: String,
    pub selected: Vec<String>,
    pub attempts: Vec<Attempt>,
    pub revising: bool,
    pub input_chars: usize,
    pub deliveries: Vec<Delivery>,
    pub started: u64,
    pub elapsed: u64,
    pub reused: bool,
    pub instruction: String,
    pub original: Option<String>,
    pub status: Status,
    pub text: String,
    pub error: Option<String>,
}

// Only v0.3 records lack IDs. An explicit empty inputs array is a parallel entry point.
fn migrate_chain<T>(steps: &mut [Step<T>]) -> bool {
    if steps.is_empty() || steps.iter().any(|s| !s.id.is_empty()) {
        return false;
    }
    for (i, s) in steps.iter_mut().enumerate() {
        s.id = format!("step-{}", i + 1);
        if i > 0 {
            s.inputs = vec![format!("step-{i}")]
        }
        s.x = 64;
        s.y = 40 + i as i32 * 168;
    }
    true
}
pub fn migrate_library(lib: &mut Library) {
    for f in &mut lib.flows {
        migrate_chain(&mut f.steps);
    }
}
pub fn migrate_chat(c: &mut Chat) {
    let Some(snapshot) = &mut c.workflow else {
        return;
    };
    if migrate_chain(&mut snapshot.stages) && c.messages.len() >= 2 {
        let mut nodes = vec![NodeResult::default(); snapshot.stages.len()];
        for (n, m) in nodes.iter_mut().zip(c.messages.drain(1..)) {
            n.status = if m.error.is_some() || m.pending {
                Status::Failed
            } else {
                Status::Done
            };
            n.text = m.text;
            n.error = m.error;
        }
        let last = nodes.last().unwrap();
        let complete = last.status == Status::Done;
        c.messages.push(Message {
            files: vec![],
            progress: Default::default(),
            role: "assistant".into(),
            agent: None,
            text: if complete {
                last.text.clone()
            } else {
                String::new()
            },
            pending: false,
            error: (!complete).then(|| "上次编排未完成。".into()),
            nodes,
        });
    }
}
// Check the DAG independently of the visual positions and insertion order.
fn validate<T>(steps: &[Step<T>]) -> Result<usize, String> {
    if !(1..=24).contains(&steps.len()) {
        return Err("每个编排需要 1 至 24 个节点。".into());
    }
    let mut ids = HashSet::new();
    for s in steps {
        check(&s.id, 64, "节点标识")?;
        if !ids.insert(&s.id) || !(0..=20000).contains(&s.x) || !(0..=20000).contains(&s.y) {
            return Err("节点重复或超出画布。".into());
        }
    }
    let mut upstream = HashSet::new();
    for s in steps {
        let mut seen = HashSet::new();
        for i in &s.inputs {
            if !ids.contains(i) || !seen.insert(i) || i == &s.id {
                return Err("请检查连线：节点不存在、重复连接或连接自身。".into());
            }
            upstream.insert(i);
        }
    }
    let mut done = HashSet::new();
    while done.len() < steps.len() {
        let s = steps
            .iter()
            .find(|s| !done.contains(&s.id) && s.inputs.iter().all(|i| done.contains(i)))
            .ok_or("连线不能形成循环。")?;
        done.insert(&s.id);
    }
    let mut ends = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| !upstream.contains(&s.id));
    let last = ends.next().unwrap().0;
    if ends.next().is_some() {
        return Err("请将所有分支连接到一个最终答复节点。".into());
    }
    routing::validate(steps)?;
    Ok(last)
}

fn check(s: &str, n: usize, label: &str) -> Result<(), String> {
    if s.trim().is_empty() || s.chars().count() > n {
        return Err(format!("{label}应为 1 至 {n} 个字符。"));
    }
    Ok(())
}
fn upsert<T>(items: &mut Vec<T>, item: T, matches: impl Fn(&T) -> bool) {
    if let Some(old) = items.iter_mut().find(|x| matches(x)) {
        *old = item;
    } else {
        items.push(item);
    }
}
impl Library {
    pub fn example(agent: Agent) -> Self {
        let roles = [
            ("plan","需求分析师","梳理用户的目标、约束和验收标准。标出缺失的信息与合理假设，为下一步提供简明的需求清单。"),
            ("design","方案设计师","独立分析用户的当前问题，给出一份具体可执行的方案，明确关键步骤、取舍和交付物。"),
            ("review","评审负责人","检查前序方案是否满足原始目标，修正遗漏和矛盾。直接输出一份可交付的最终方案和验收清单。"),
        ].into_iter().map(|(id,name,duty)|Role{id:id.into(),name:name.into(),duty:duty.into(),agent,selection:Selection::default()}).collect::<Vec<_>>();
        let steps = roles
            .iter()
            .enumerate()
            .map(|(i, r)| Step {
                id: r.id.clone(),
                role: r.id.clone(),
                note: String::new(),
                review: false,
                control: Control::Task,
                include_question: false,
                include_ancestors: false,
                include_history: false,
                include_attachments: false,
                exclude_history: false,
                exclude_attachments: false,
                inputs: if i == 2 {
                    vec!["plan".into(), "design".into()]
                } else {
                    vec![]
                },
                x: [36, 316, 176][i],
                y: [54, 54, 258][i],
            })
            .collect();
        Self {
            initialized: true,
            roles,
            flows: vec![Flow {
                id: "example".into(),
                name: "双视角分析与评审".into(),
                steps,
                context_mode: ContextMode::Smart,
            }],
        }
    }
    pub fn remove(&mut self, kind: &str, id: &str) -> Result<(), String> {
        match kind {
            "role" => {
                if let Some(f) = self
                    .flows
                    .iter()
                    .find(|f| f.steps.iter().any(|s| s.role == id))
                {
                    return Err(format!(
                        "「{}」正在使用这个角色，请先从流程中移除并保存。",
                        f.name
                    ));
                }
                self.roles.retain(|r| r.id != id);
            }
            "flow" => self.flows.retain(|f| f.id != id),
            _ => return Err("未知的删除类型".into()),
        }
        Ok(())
    }
    pub fn save_flow(&mut self, mut flow: Flow) -> Result<(), String> {
        flow.name = flow.name.trim().into();
        check(&flow.id, 64, "流程标识")?;
        check(&flow.name, 50, "流程名称")?;
        if self
            .flows
            .iter()
            .any(|f| f.name == flow.name && f.id != flow.id)
        {
            return Err("已有同名流程，请换个名称。".into());
        }
        validate(&flow.steps)?;
        for step in &flow.steps {
            if !self.roles.iter().any(|r| r.id == step.role) {
                return Err("流程中有已删除的角色。".into());
            }
            if step.note.chars().count() > 2000 {
                return Err("单步补充要求最多 2000 字。".into());
            }
        }
        let id = flow.id.clone();
        upsert(&mut self.flows, flow, |f| f.id == id);
        Ok(())
    }
}

fn compact_context(text: &str, limit: usize) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    if chars.len() <= limit {
        return text.to_owned();
    }
    if limit < 32 {
        return chars.into_iter().take(limit).collect();
    }
    let omitted = chars.len() - limit + 24;
    let marker = format!("\n[中间省略约 {omitted} 字符]\n");
    let content_budget = limit.saturating_sub(marker.chars().count());
    let head = content_budget * 3 / 4;
    let tail = content_budget - head;
    let beginning = chars.iter().take(head).collect::<String>();
    let ending = chars.iter().skip(chars.len() - tail).collect::<String>();
    format!("{beginning}{marker}{ending}")
}
pub(crate) fn awaiting_review(m: &Message) -> bool {
    !m.pending && m.error.is_none() && m.nodes.iter().any(|n| n.status == Status::Review)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Cancel,
}

impl Desktop {
    fn resolved(&self, role: &Role) -> Result<Selection, String> {
        if !self
            .tools
            .iter()
            .any(|t| t.id == role.agent && t.path.is_some())
        {
            return Err(format!(
                "「{}」的智能体未检测到，请先重新检测并检查安装状态。",
                role.name
            ));
        }
        self.catalogs
            .get(&role.agent)
            .ok_or("正在读取模型，请稍候。")?
            .resolve(role.agent, &role.selection)
            .map_err(|e| format!("「{}」：{e}", role.name))
    }
    pub fn save_role(&mut self, mut role: Role) -> Result<(), String> {
        role.name = role.name.trim().into();
        role.duty = role.duty.trim().into();
        check(&role.id, 64, "角色标识")?;
        check(&role.name, 32, "角色名")?;
        check(&role.duty, 8000, "职责")?;
        if self
            .data
            .library
            .roles
            .iter()
            .any(|r| r.id != role.id && r.name == role.name)
        {
            return Err("已有同名角色，请换个名称。".into());
        }
        self.resolved(&role)?;
        let id = role.id.clone();
        upsert(&mut self.data.library.roles, role, |r| r.id == id);
        Ok(())
    }
    fn snapshot(&self, id: &str) -> Result<Snapshot, String> {
        let lib = &self.data.library;
        let flow = lib
            .flows
            .iter()
            .find(|f| f.id == id)
            .ok_or("请先保存流程。")?;
        validate(&flow.steps)?;
        let mut stages = vec![];
        for step in &flow.steps {
            let mut role = lib
                .roles
                .iter()
                .find(|r| r.id == step.role)
                .ok_or("找不到角色。")?
                .clone();
            if matches!(step.control, Control::Merge) {
                role.name = "本地合并".into();
                role.duty = "按连线顺序展示有效上游原文，不额外调用模型。".into();
            } else if matches!(step.control, Control::Condition { .. }) {
                role.name = "条件判断".into();
                role.duty = "按文本规则分流，不调用智能体。".into();
            } else {
                role.selection = self.resolved(&role)?;
            }
            stages.push(Stage {
                id: step.id.clone(),
                inputs: step.inputs.clone(),
                x: step.x,
                y: step.y,
                role,
                note: step.note.clone(),
                review: step.review,
                control: step.control.clone(),
                include_question: step.include_question,
                include_ancestors: step.include_ancestors,
                include_history: step.include_history,
                include_attachments: step.include_attachments,
                exclude_history: step.exclude_history,
                exclude_attachments: step.exclude_attachments,
            });
        }
        Ok(Snapshot {
            id: id.into(),
            name: flow.name.clone(),
            stages,
            context_mode: flow.context_mode,
        })
    }
    fn spawn_stage(&self, chat: &Chat, index: usize) -> Result<Job, String> {
        let flow = chat.workflow.as_ref().ok_or("不是编排记录。")?;
        let access = self.access_for(&chat.cwd)?;
        let (input, mut delivery) = flow.prompt(index, &chat.messages, access)?;
        let input = self.with_memory(&chat.cwd, input);
        delivery.started = now();
        let role = &flow.stages[index].role;
        let tool = self
            .tools
            .iter()
            .find(|t| t.id == role.agent)
            .ok_or("找不到角色智能体。")?;
        let stage = &flow.stages[index];
        let receives_attachments = if stage.inputs.is_empty() {
            !stage.exclude_attachments
        } else {
            stage.include_attachments
        };
        let files = if receives_attachments {
            &chat.messages[chat.messages.len() - 2].files[..]
        } else {
            &[]
        };
        let attachment_budget = match flow.context_mode {
            ContextMode::Smart => usize::MAX,
            ContextMode::Economy => 12_000,
            ContextMode::Balanced => 32_000,
            ContextMode::Full => 100_000,
        };
        let payload =
            Payload::load_limited(&self.attachment_dir(), files, input, attachment_budget)?;
        delivery.chars = payload.text.chars().count();
        delivery.shortened.extend(payload.clipped.iter().cloned());
        delivery.check_limit()?;
        let input = payload.cli_input(role.agent)?;
        let images = if matches!(role.agent, Agent::Dsh | Agent::Codex) {
            payload.images_as_data()?
        } else {
            vec![]
        };
        let child = tool.start_chat(&chat.cwd, None, &role.selection, &payload.images, access)?;
        Ok(Job {
            access,
            child,
            agent: role.agent,
            cwd: chat.cwd.clone(),
            session: None,
            selection: role.selection.clone(),
            input,
            images,
            index: Some(index),
            generation: self.runs[&chat.id].generation,
            chat_id: chat.id.clone(),
            delivery,
        })
    }
    #[cfg(test)]
    pub fn launch(&mut self, flow_id: &str, text: &str) -> Result<Vec<Job>, String> {
        self.launch_with(flow_id, text, Batch::default())
    }
    #[cfg(test)]
    pub fn launch_with(
        &mut self,
        flow_id: &str,
        text: &str,
        batch: Batch,
    ) -> Result<Vec<Job>, String> {
        self.launch_for(self.data.active.clone(), flow_id, text, batch)
    }
    #[cfg(test)]
    pub fn launch_for(
        &mut self,
        target: Option<String>,
        flow_id: &str,
        text: &str,
        batch: Batch,
    ) -> Result<Vec<Job>, String> {
        self.launch_context(target, flow_id, text, batch, None)
    }
    pub fn launch_context(
        &mut self,
        target: Option<String>,
        flow_id: &str,
        text: &str,
        batch: Batch,
        mode: Option<ContextMode>,
    ) -> Result<Vec<Job>, String> {
        self.available(target.as_deref())?;
        check(text, 50000, "消息")?;
        if target.is_none() && !self.data.cwd.is_dir() {
            return Err("请先选择有效的工作目录。".into());
        }
        let mut snapshot = if let Some(id) = &target {
            let c = self
                .data
                .chats
                .iter()
                .find(|c| c.id == *id)
                .ok_or("对话不存在。")?;
            if c.messages.last().is_some_and(awaiting_review) {
                return Err("请先确认节点结果或结束本轮。".into());
            }
            c.workflow
                .clone()
                .filter(|f| f.id == flow_id)
                .ok_or("对话已切换。")?
        } else {
            self.snapshot(flow_id)?
        };
        if let Some(mode) = mode {
            if target.is_some() && snapshot.context_mode != mode {
                return Err("上下文策略已更改，请确认后再发送。".into());
            }
            snapshot.context_mode = mode;
        }
        let count = snapshot.stages.len();
        validate(&snapshot.stages)?;
        for stage in &snapshot.stages {
            if stage.control.local() {
                continue;
            }
            let receives_attachments = if stage.inputs.is_empty() {
                !stage.exclude_attachments
            } else {
                stage.include_attachments
            };
            if !receives_attachments {
                continue;
            }
            let role = &stage.role;
            attachments::supported(
                &batch.files,
                role.agent,
                &role.selection,
                self.catalogs.get(&role.agent),
            )
            .map_err(|e| format!("「{}」：{e}", role.name))?;
        }
        let id = self.begin_for(target, None, text, batch.commit());
        let c = self.running_chat(&id).unwrap();
        c.workflow = Some(snapshot);
        c.messages.last_mut().unwrap().nodes = vec![NodeResult::default(); count];
        self.prepare_flow_scan(&id);
        Ok(self.schedule(&id))
    }
    pub fn set_context(&mut self, id: &str, mode: ContextMode) -> Result<(), String> {
        let index = self.idle_chat(id)?;
        let chat = &mut self.data.chats[index];
        if chat.messages.last().is_some_and(awaiting_review) {
            return Err("请先完成本轮人工确认。".into());
        }
        chat.workflow
            .as_mut()
            .ok_or("仅编排对话可切换上下文。")?
            .context_mode = mode;
        self.save();
        Ok(())
    }
    fn idle_chat(&self, id: &str) -> Result<usize, String> {
        self.available(Some(id))?;

        self.data
            .chats
            .iter()
            .position(|c| c.id == id)
            .ok_or("对话不存在。".into())
    }
    fn resume_flow(&mut self, index: usize) -> Vec<Job> {
        let c = &mut self.data.chats[index];
        let m = c.messages.last_mut().unwrap();
        m.pending = true;
        m.text.clear();
        m.error = None;
        let id = c.id.clone();
        self.start_run(&id, None);
        self.prepare_flow_scan(&id);
        self.schedule(&id)
    }
    pub fn decide(
        &mut self,
        id: &str,
        turn: u64,
        node: &str,
        decision: Decision,
        text: Option<String>,
    ) -> Result<Vec<Job>, String> {
        let index = self.idle_chat(id)?;
        let c = &mut self.data.chats[index];
        let stages = &c.workflow.as_ref().ok_or("不是编排对话。")?.stages;
        validate(stages)?;
        let i = stages
            .iter()
            .position(|s| s.id == node && s.review)
            .ok_or("无效的确认节点。")?;
        let m = c
            .messages
            .last_mut()
            .filter(|m| {
                awaiting_review(m)
                    && m.progress.started == turn
                    && m.nodes.len() == stages.len()
                    && m.nodes[i].status == Status::Review
            })
            .ok_or("此节点已处理或轮次已切换。")?;
        match decision {
            Decision::Cancel => {
                for n in &mut m.nodes {
                    if n.status == Status::Review {
                        n.status = Status::Stopped;
                    }
                }
                m.error = Some("已在人工确认时结束本轮。".into());
                c.pause("上轮已取消");
                self.save();
                Ok(vec![])
            }
            Decision::Approve => {
                let n = &mut m.nodes[i];
                if let Some(text) = text.filter(|t| t != &n.text) {
                    check(&text, 150000, "修改后的结果")?;
                    n.original = Some(std::mem::replace(&mut n.text, text));
                }
                n.status = Status::Done;
                Ok(self.resume_flow(index))
            }
        }
    }
    // Start a separate conversation at any completed exchange. Only descendants
    // of the chosen node lose their results, regardless of insertion order.
    pub fn fork_node(
        &mut self,
        id: &str,
        message: usize,
        node: &str,
        instruction: String,
    ) -> Result<Vec<Job>, String> {
        let index = self.idle_chat(id)?;
        let source = &self.data.chats[index];
        let stages = &source.workflow.as_ref().ok_or("不是编排对话。")?.stages;
        validate(stages)?;
        let target = stages
            .iter()
            .position(|s| s.id == node)
            .ok_or("找不到重跑节点。")?;
        let instruction = instruction.trim();
        if instruction.chars().count() > 2000 {
            return Err("补充要求最多 2000 字。".into());
        }
        if message % 2 != 1
            || !source.messages.get(message).is_some_and(|m| {
                m.role == "assistant"
                    && !m.pending
                    && m.error.is_none()
                    && m.nodes.len() == stages.len()
                    && m.nodes[target].status == Status::Done
                    && !stages[target].control.local()
                    && m.nodes
                        .iter()
                        .all(|n| matches!(n.status, Status::Done | Status::Skipped))
            })
        {
            return Err("只能从已完成的编排答复创建分支。".into());
        }
        let mut affected = HashSet::from([node]);
        loop {
            let count = affected.len();
            for s in stages {
                if s.inputs.iter().any(|p| affected.contains(p.as_str())) {
                    affected.insert(s.id.as_str());
                }
            }
            if count == affected.len() {
                break;
            }
        }
        let mut fork = source.clone();
        fork.messages.truncate(message + 1);
        fork.id = uuid::Uuid::new_v4().to_string();
        fork.pinned = false;
        fork.queue.clear();
        fork.hold = None;
        fork.reviews.clear();
        for m in &mut fork.messages {
            m.progress.copied = true;
        }
        fork.title = format!("分支 · {} · {}", stages[target].role.name, source.title)
            .chars()
            .take(80)
            .collect();
        fork.updated = now() as u128;
        let m = fork.messages.last_mut().unwrap();
        m.progress = crate::stream::Progress {
            started: now(),
            ..Default::default()
        };
        for (n, stage) in m.nodes.iter_mut().zip(stages) {
            if affected.contains(stage.id.as_str()) {
                *n = NodeResult::default();
            } else {
                n.reused = n.status == Status::Done;
                n.deliveries.clear();
            }
        }
        m.nodes[target].instruction = instruction.into();
        self.data.active = Some(fork.id.clone());
        self.data.chats.insert(0, fork);
        Ok(self.resume_flow(0))
    }
    pub fn retry(&mut self, id: &str) -> Result<Vec<Job>, String> {
        let index = self.idle_chat(id)?;
        let c = &mut self.data.chats[index];
        let stages = &c.workflow.as_ref().ok_or("不是编排对话。")?.stages;
        validate(stages)?;
        let m = c
            .messages
            .last_mut()
            .filter(|m| m.error.is_some() && m.nodes.len() == stages.len())
            .ok_or("没有可重试的节点。")?;
        for n in &mut m.nodes {
            if !matches!(n.status, Status::Done | Status::Review | Status::Skipped) {
                *n = NodeResult {
                    instruction: std::mem::take(&mut n.instruction),
                    attempts: std::mem::take(&mut n.attempts),
                    deliveries: std::mem::take(&mut n.deliveries),
                    revising: n.revising,
                    ..Default::default()
                };
            }
        }
        Ok(self.resume_flow(index))
    }
    // Called under the desktop lock. Reserve each ready node before releasing any worker.
    fn schedule(&mut self, id: &str) -> Vec<Job> {
        let mut jobs = vec![];
        let chat = self.data.chats.iter().position(|c| c.id == id).unwrap();
        let c = &mut self.data.chats[chat];
        let stages = &c.workflow.as_ref().unwrap().stages;
        let (reply, past) = c.messages.split_last_mut().unwrap();
        let ready = routing::ready(stages, &mut reply.nodes, &past.last().unwrap().text);
        for index in ready {
            if self.runs[id].branches.len() >= 4 {
                break;
            }
            let job = self.spawn_stage(&self.data.chats[chat], index);
            let n = &mut self.data.chats[chat].messages.last_mut().unwrap().nodes[index];
            match job {
                Ok(job) => {
                    n.input_chars = job.delivery.chars;
                    n.deliveries.push(job.delivery.clone());
                    self.runs
                        .get_mut(id)
                        .unwrap()
                        .branches
                        .insert(index, job.child.id());
                    n.status = Status::Running;
                    n.started = now();
                    jobs.push(job);
                }
                Err(e) => {
                    n.status = Status::Failed;
                    n.error = Some(e);
                }
            }
        }
        if self.runs[id].branches.is_empty() {
            let c = &mut self.data.chats[chat];
            let end = validate(&c.workflow.as_ref().unwrap().stages).unwrap();
            let m = c.messages.last_mut().unwrap();
            let error = if m.nodes[end].status == Status::Done {
                m.text.clone_from(&m.nodes[end].text);
                None
            } else if m.nodes.iter().any(|n| n.status == Status::Review) {
                None
            } else {
                Some("部分节点执行失败，未生成最终答复。可展开查看原因。".into())
            };
            self.finish(id, error);
        } else {
            self.runs.get_mut(id).unwrap().status =
                format!("正在执行 {} 个节点…", self.runs[id].branches.len());
            self.save();
        }
        jobs
    }
    pub fn complete_node(&mut self, id: &str, index: usize, error: Option<String>) -> Vec<Job> {
        self.runs.get_mut(id).unwrap().branches.remove(&index);
        let c = self.running_chat(id).unwrap();
        let stages = &c.workflow.as_ref().unwrap().stages;
        let nodes = &mut c.messages.last_mut().unwrap().nodes;
        nodes[index].elapsed = now().saturating_sub(nodes[index].started);
        if let Some(e) = error.or_else(|| routing::resolve(stages, nodes, index).err()) {
            nodes[index].status = Status::Failed;
            nodes[index].error = Some(e);
        }
        self.schedule(id)
    }
}
#[cfg(test)]
#[path = "context_tests.rs"]
mod context_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use std::{fs, path::PathBuf};

    fn setup() -> (Desktop, PathBuf) {
        let cwd = std::env::temp_dir();
        let path = cwd.join(format!("tide-test-{}.json", uuid::Uuid::new_v4()));
        let mut desk = Desktop::load(path.clone(), cwd).unwrap();
        desk.data.library = Library::example(Agent::Codex);
        (desk, path)
    }
    fn mock(d: &mut Desktop, path: &std::path::Path) {
        let stub = path.with_extension("js");
        fs::write(
            &stub,
            "process.stdin.resume();process.stdin.on('end',()=>process.exit(0))",
        )
        .unwrap();
        d.tools
            .iter_mut()
            .find(|t| t.id == Agent::Codex)
            .unwrap()
            .path = Some(stub);
        d.catalogs.insert(Agent::Codex, Catalog::default());
    }
    fn finish(d: &mut Desktop, mut job: Job, text: &str) -> Vec<Job> {
        drop(job.child.stdin.take());
        job.child.wait().unwrap();
        let i = job.index.unwrap();
        d.running_chat(&job.chat_id)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .nodes[i]
            .text = text.into();
        d.complete_node(
            &job.chat_id,
            i,
            text.is_empty().then(|| "test failure".into()),
        )
    }
    fn branch(d: &mut Desktop, control: Control) {
        // Put the router last deliberately: canvas insertion order is not execution order.
        let steps = &mut d.data.library.flows[0].steps;
        let mut gate = steps[0].clone();
        gate.id = "gate".into();
        gate.control = control;
        steps[0].inputs = vec![gate.id.clone()];
        steps[1].inputs = vec![gate.id.clone()];
        steps.push(gate);
    }
    fn condition() -> Control {
        Control::Condition {
            op: routing::Operator::Contains,
            value: "error".into(),
            yes: "plan".into(),
            no: "design".into(),
        }
    }
    #[test]
    fn local_merge_is_terminal_zero_call_and_preserves_every_approved_byte() {
        let (mut desk, path) = setup();
        mock(&mut desk, &path);
        desk.data.library.flows[0].steps[2].control = Control::Merge;
        desk.data.library.roles[2].agent = Agent::Dsh;
        desk.tools.retain(|t| t.id == Agent::Codex);
        let mut roots = desk.launch("example", "test").unwrap();
        assert_eq!(roots.len(), 2);
        let id = desk.data.active.clone().unwrap();
        assert!(desk.set_context(&id, ContextMode::Economy).is_err());
        let long = format!(
            "开始{}中间-ONLY-327{}结尾",
            "前".repeat(13000),
            "后".repeat(13000)
        );
        assert!(finish(&mut desk, roots.pop().unwrap(), "第二份").is_empty());
        assert!(finish(&mut desk, roots.pop().unwrap(), &long).is_empty());
        assert!(desk.runs.is_empty());
        let answer = &desk.data.chats[0].messages[1];
        assert!(answer.text.contains(&long) && answer.text.ends_with("第二份"));
        assert_eq!(answer.nodes[2].status, Status::Done);
        assert!(answer.nodes[2].deliveries.is_empty());
        assert!(desk.fork_node(&id, 1, "review", String::new()).is_err());
        desk.set_context(&id, ContextMode::Economy).unwrap();
        let mut restored = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        assert!(
            restored.data.chats[0]
                .workflow
                .as_ref()
                .unwrap()
                .context_mode
                == ContextMode::Economy
        );
        assert!(restored.data.library.flows[0].context_mode == ContextMode::Smart);
        assert!(
            restored
                .launch_context(
                    Some(id),
                    "example",
                    "stale",
                    Batch::default(),
                    Some(ContextMode::Smart)
                )
                .is_err()
        );
        clean(path);
    }
    #[test]
    fn local_merge_waits_for_reviews_and_never_emits_skipped_branches() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        branch(&mut d, condition());
        d.data.library.flows[0].steps[2].control = Control::Merge;
        d.data.library.flows[0].steps[1].review = true;
        let mut jobs = d
            .launch_context(
                None,
                "example",
                "ok",
                Batch::default(),
                Some(ContextMode::Balanced),
            )
            .unwrap();
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].delivery.mode == ContextMode::Balanced);
        finish(&mut d, jobs.pop().unwrap(), "unapproved");
        let id = d.data.active.clone().unwrap();
        assert!(d.set_context(&id, ContextMode::Smart).is_err());
        let turn = d.data.chats[0].messages[1].progress.started;
        assert!(
            d.decide(
                &id,
                turn,
                "design",
                Decision::Approve,
                Some("approved".into())
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(d.data.chats[0].messages[1].text, "approved");
        clean(path);
    }
    #[test]
    fn delivery_log_survives_revision_and_full_draft_and_feedback_reach_author() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        revisions(&mut d);
        let first = d.launch("example", "revise").unwrap().pop().unwrap();
        let draft = format!("{}KEEP-OLD{}", "a".repeat(17000), "b".repeat(14000));
        let feedback = format!("{}REQUIREMENT{}", "c".repeat(1500), "d".repeat(1500));
        let review = finish(&mut d, first, &draft).pop().unwrap();
        let rejection = format!(
            "redo\n{}",
            serde_json::json!({"pass":false,"feedback":feedback})
        );
        let redo = finish(&mut d, review, &rejection).pop().unwrap();
        assert!(redo.input.contains(&draft) && redo.input.contains(&feedback));
        let review = finish(&mut d, redo, "improved").pop().unwrap();
        assert!(!review.input.contains("KEEP-OLD"));
        let last = finish(&mut d, review, "approved\n{\"pass\":true}")
            .pop()
            .unwrap();
        finish(&mut d, last, "done");
        let restored = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        let nodes = &restored.data.chats[0].messages[1].nodes;
        assert_eq!(
            nodes.iter().map(|n| n.deliveries.len()).collect::<Vec<_>>(),
            vec![2, 2, 1]
        );
        clean(path);
    }
    #[test]
    fn smart_overflow_stops_before_spawn_then_retry_only_replaces_failed_node() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        let mut jobs = d.launch("example", "test").unwrap();
        let id = d.data.active.clone().unwrap();
        finish(&mut d, jobs.pop().unwrap(), &"甲".repeat(61000));
        assert!(finish(&mut d, jobs.pop().unwrap(), &"乙".repeat(61000)).is_empty());
        let node = &d.data.chats[0].messages[1].nodes[2];
        assert!(node.error.as_deref().unwrap().contains("120,000"));
        assert!(node.deliveries.is_empty());
        d.set_context(&id, ContextMode::Balanced).unwrap();
        let mut retry = d.retry(&id).unwrap();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].index, Some(2));
        assert_eq!(retry[0].delivery.shortened.len(), 2);
        finish(&mut d, retry.pop().unwrap(), "done");
        assert!(
            d.data.chats[0].messages[1]
                .nodes
                .iter()
                .all(|n| n.deliveries.len() == 1)
        );
        clean(path);
    }
    #[test]
    fn local_condition_follows_each_turn_and_join_omits_skipped_inputs() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        branch(&mut d, condition());
        for (query, chosen, skipped) in [("ERROR!", 0, 1), ("ok", 1, 0)] {
            let mut jobs = d.launch("example", query).unwrap();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].index, Some(chosen));
            let mut join = finish(&mut d, jobs.pop().unwrap(), "selected-result");
            assert_eq!(join.len(), 1);
            assert!(join[0].input.contains("selected-result"));
            assert!(
                !join[0]
                    .input
                    .contains(&format!("--- 上游 {} ·", skipped + 1))
            );
            finish(&mut d, join.pop().unwrap(), "answer");
            let reply = d.data.chats[0].messages.last().unwrap();
            assert_eq!(reply.nodes[skipped].status, Status::Skipped);
            assert_eq!(reply.nodes[3].text, query);
            assert_eq!(reply.text, "answer");
        }
        clean(path);
    }
    #[test]
    fn local_rule_waits_for_approved_input_and_retry_keeps_skip() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        branch(&mut d, condition());
        let steps = &mut d.data.library.flows[0].steps;
        let mut source = steps[0].clone();
        source.inputs.clear();
        source.review = true;
        source.id = "source".into();
        steps[3].inputs.push(source.id.clone());
        steps.push(source);
        let first = d.launch("example", "ok").unwrap().pop().unwrap();
        let id = first.chat_id.clone();
        assert!(finish(&mut d, first, "ok").is_empty());
        let reply = d.data.chats[0].messages.last().unwrap();
        assert_eq!(reply.nodes[3].status, Status::Waiting);
        let mut jobs = d
            .decide(
                &id,
                reply.progress.started,
                "source",
                Decision::Approve,
                Some("error".into()),
            )
            .unwrap();
        assert_eq!(jobs[0].index, Some(0));
        finish(&mut d, jobs.pop().unwrap(), "");
        let mut retry = d.retry(&id).unwrap();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].index, Some(0));
        let mut final_job = finish(&mut d, retry.pop().unwrap(), "fixed");
        finish(&mut d, final_job.pop().unwrap(), "done");
        assert!(d.fork_node(&id, 1, "design", "".into()).is_err());
        assert!(d.fork_node(&id, 1, "gate", "".into()).is_err());
        clean(path);
    }
    #[test]
    fn supervisor_selects_only_connected_candidates_or_fails_closed() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        branch(&mut d, Control::Supervisor);
        for invalid in [
            "oops",
            "{}",
            r#"{"select":[]}"#,
            r#"{"select":[1,1]}"#,
            r#"{"select":[3]}"#,
        ] {
            let job = d.launch("example", "dispatch").unwrap().pop().unwrap();
            assert!(job.input.contains("#1 需求分析师"));
            assert!(finish(&mut d, job, &format!("plan\n{invalid}")).is_empty());
            assert!(d.data.chats[0].messages.last().unwrap().error.is_some());
        }
        for (picks, count) in [("[2]", 1), ("[1,2]", 2)] {
            let job = d.launch("example", "dispatch").unwrap().pop().unwrap();
            let mut jobs = finish(&mut d, job, &format!("assign\n{{\"select\":{picks}}}"));
            assert_eq!(jobs.len(), count);
            assert_eq!(jobs.last().unwrap().index, Some(1));
            assert!(jobs[0].input.contains("assign"));
            assert!(!jobs[0].input.contains("\"select\""));
            if count == 2 {
                assert!(finish(&mut d, jobs.pop().unwrap(), "second").is_empty())
            }
            let mut end = finish(&mut d, jobs.pop().unwrap(), "chosen");
            finish(&mut d, end.pop().unwrap(), "answer");
        }
        clean(path);
    }
    fn revisions(d: &mut Desktop) {
        let steps = &mut d.data.library.flows[0].steps;
        steps[1].inputs = vec!["plan".into()];
        steps[2].inputs = vec!["design".into()];
        steps[1].control = Control::Revision {
            target: "plan".into(),
            limit: 1,
        };
    }
    #[test]
    fn rejection_returns_feedback_then_passes_or_stops_at_limit() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        revisions(&mut d);
        let reject = "revise\n{\"pass\":false,\"feedback\":\"add details\"}";
        for pass in [true, false] {
            let job = d.launch("example", "write").unwrap().pop().unwrap();
            let mut review = finish(&mut d, job, "draft-one");
            let mut redo = finish(&mut d, review.pop().unwrap(), reject);
            assert_eq!(redo.len(), 1);
            assert_eq!(redo[0].index, Some(0));
            assert!(redo[0].input.contains("draft-one") && redo[0].input.contains("add details"));
            let mut review = finish(&mut d, redo.pop().unwrap(), "draft-two");
            assert!(review[0].input.contains("draft-two"));
            let mut next = finish(
                &mut d,
                review.pop().unwrap(),
                if pass {
                    "accepted\n{\"pass\":true}"
                } else {
                    reject
                },
            );
            if pass {
                assert_eq!(next[0].index, Some(2));
                assert!(next[0].input.contains("accepted"));
                finish(&mut d, next.pop().unwrap(), "answer");
            } else {
                assert!(next.is_empty());
                let c = &d.data.chats[0];
                let m = c.messages.last().unwrap();
                assert!(m.error.is_some());
                assert!(m.nodes[1].error.as_ref().unwrap().contains("上限"));
                assert_eq!(m.nodes[0].attempts[0].text, "draft-one");
                assert_eq!(m.nodes[2].status, Status::Waiting);
                let id = c.id.clone();
                let job = d.retry(&id).unwrap().pop().unwrap();
                assert!(finish(&mut d, job, reject).is_empty());
            }
        }
        clean(path);
    }
    #[test]
    fn dispatch_and_revision_survive_restart_at_manual_checkpoint() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        branch(&mut d, Control::Supervisor);
        let steps = &mut d.data.library.flows[0].steps;
        let mut gate = steps[2].clone();
        gate.id = "check".into();
        gate.inputs = vec!["plan".into()];
        gate.review = true;
        gate.control = Control::Revision {
            target: "plan".into(),
            limit: 2,
        };
        steps[2].inputs[0] = gate.id.clone();
        steps.push(gate);
        let job = d.launch("example", "dispatch").unwrap().pop().unwrap();
        let id = job.chat_id.clone();
        let mut author = finish(&mut d, job, "assign\n{\"select\":[1]}");
        let mut check = finish(&mut d, author.pop().unwrap(), "draft");
        let mut redo = finish(
            &mut d,
            check.pop().unwrap(),
            "fix\n{\"pass\":false,\"feedback\":\"details\"}",
        );
        let mut check = finish(&mut d, redo.pop().unwrap(), "fixed");
        assert!(finish(&mut d, check.pop().unwrap(), "approved\n{\"pass\":true}").is_empty());
        let mut d = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        mock(&mut d, &path);
        let m = d.data.chats[0].messages.last().unwrap();
        let turn = m.progress.started;
        assert!(awaiting_review(m));
        assert_eq!(m.nodes[4].attempts.len(), 1);
        assert_eq!(m.nodes[1].status, Status::Skipped);
        assert!(d.launch("example", "bypass").is_err());
        let mut join = d
            .decide(
                &id,
                turn,
                "check",
                Decision::Approve,
                Some("human result".into()),
            )
            .unwrap();
        assert_eq!(join.len(), 1);
        assert_eq!(join[0].index, Some(2));
        assert!(join[0].input.contains("human result"));
        finish(&mut d, join.pop().unwrap(), "answer");
        clean(path);
    }
    #[test]
    fn no_leaky_revision_path_or_bypass_into_candidate() {
        let (mut d, _) = setup();
        revisions(&mut d);
        let steps = &mut d.data.library.flows[0].steps;
        steps[2].inputs.push("plan".into());
        assert!(validate(steps).is_err());
        steps[2].inputs.pop();
        steps[0].inputs.push("design".into());
        assert!(validate(steps).is_err());
        d.data.library = Library::example(Agent::Codex);
        branch(&mut d, condition());
        let steps = &mut d.data.library.flows[0].steps;
        steps[1].inputs.push("plan".into());
        assert!(validate(steps).is_err());
    }
    #[test]
    fn interleaved_chats_and_popout_keep_their_own_jobs_and_selection() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].steps.truncate(1);
        let a = d.launch("example", "alpha").unwrap().pop().unwrap();
        let first = a.chat_id.clone();
        let b = d
            .launch_for(None, "example", "beta", Batch::default())
            .unwrap()
            .pop()
            .unwrap();
        let second = b.chat_id.clone();
        assert!(d.current(&first, a.generation, Some(0), a.child.id()));
        assert!(!d.current(&second, a.generation, Some(0), b.child.id()));
        assert!(d.available(Some(&first)).is_err());
        finish(&mut d, a, "alpha-result");
        let mut next = d
            .launch_for(
                Some(first.clone()),
                "example",
                "alpha-followup",
                Batch::default(),
            )
            .unwrap()
            .pop()
            .unwrap();
        assert!(next.input.contains("alpha-result"));
        assert_eq!(d.data.active.as_ref(), Some(&second));
        let generation = next.generation;
        let pid = next.child.id();
        d.stop(&first);
        drop(next.child.stdin.take());
        let _ = next.child.wait();
        assert!(!d.current(&first, generation, Some(0), pid));
        assert!(d.current(&second, b.generation, Some(0), b.child.id()));
        finish(&mut d, b, "beta-result");
        assert_eq!(
            d.data
                .chats
                .iter()
                .find(|c| c.id == second)
                .unwrap()
                .messages
                .last()
                .unwrap()
                .text,
            "beta-result"
        );
        assert!(d.runs.is_empty());
        clean(path);
    }
    #[test]
    fn four_chat_capacity_and_retry_lookup_are_scoped_to_chat_id() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        let ids = (0..4)
            .map(|_| d.begin_for(None, None, "test", vec![]))
            .collect::<Vec<_>>();
        assert!(d.available(None).is_err());
        let generation = d.runs[&ids[0]].generation;
        d.stop(&ids[0]);
        assert!(d.available(None).is_ok());
        assert!(d.prepare_for(Some(&ids[0]), vec![], true).is_ok());
        assert!(d.prepare_for(Some(&ids[1]), vec![], true).is_err());
        d.begin_for(Some(ids[0].clone()), Some(123), "again", vec![]);
        assert_eq!(d.data.active.as_ref(), Some(&ids[3]));
        assert!(!d.current(&ids[0], generation, None, 123));
        d.finish(&ids[0], None);
        d.stop_all();
        clean(path);
    }

    fn clean(path: PathBuf) {
        fs::remove_file(path.with_extension("js")).unwrap();
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn invalid_graphs_and_role_references() {
        let mut lib = Library::example(Agent::Codex);
        assert!(lib.remove("role", "plan").is_err());
        for bad in [
            vec![],
            vec!["unknown"],
            vec!["review"],
            vec!["plan", "plan", "design"],
        ] {
            let mut f = lib.flows[0].clone();
            f.steps[2].inputs = bad.into_iter().map(String::from).collect();
            assert!(lib.save_flow(f).is_err());
        }
        let mut f = lib.flows[0].clone();
        f.steps[0].inputs.push("review".into());
        assert!(lib.save_flow(f).is_err());
        let mut f = lib.flows[0].clone();
        f.steps[0].role = "review".into();
        f.steps.reverse();
        lib.save_flow(f).unwrap();
        assert_eq!(validate(&lib.flows[0].steps).unwrap(), 0);
    }
    #[test]
    fn legacy_chain_and_answer_migrate_once() {
        let (mut d, path) = setup();
        d.begin(None, "old question");
        let mut data = serde_json::to_value(&d.data).unwrap();
        let steps = data["library"]["flows"][0]["steps"].as_array_mut().unwrap();
        for n in steps {
            for key in ["id", "inputs", "x", "y"] {
                n.as_object_mut().unwrap().remove(key);
            }
        }
        let stages = d
            .data
            .library
            .roles
            .iter()
            .map(|r| serde_json::json!({"role":r,"note":""}))
            .collect::<Vec<_>>();
        let c = &mut data["chats"][0];
        c["workflow"] = serde_json::json!({"id":"old","name":"legacy","stages":stages});
        let messages = c["messages"].as_array_mut().unwrap();
        messages.pop();
        for text in ["first", "second", "final"] {
            messages.push(serde_json::json!({"role":"assistant","text":text,"pending":false}));
        }
        fs::write(&path, data.to_string()).unwrap();
        for _ in 0..2 {
            let mut loaded = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
            let m = &loaded.data.chats[0].messages;
            assert_eq!(m.len(), 2);
            assert_eq!(m[1].text, "final");
            assert_eq!(m[1].nodes[1].text, "second");
            assert_eq!(loaded.data.library.flows[0].steps[2].inputs, vec!["step-2"]);
            loaded.save();
        }
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn attachments_reach_entry_nodes_and_explicit_downstream_nodes() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        let batch = d
            .prepare(
                vec![attachments::Upload {
                    name: "计划.txt".into(),
                    mime: "text/plain".into(),
                    data: "source-568".into(),
                }],
                false,
            )
            .unwrap();
        let mut roots = d.launch_with("example", "read", batch).unwrap();
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().all(|j| j.input.contains("source-568")));
        finish(&mut d, roots.pop().unwrap(), "a");
        let mut join = finish(&mut d, roots.pop().unwrap(), "b");
        assert!(!join[0].input.contains("source-568"));
        finish(&mut d, join.pop().unwrap(), "done");

        d.data.library.flows[0].steps[2].include_attachments = true;
        d.data.library.flows[0].steps[0].exclude_attachments = true;
        let batch = d
            .prepare_for(
                None,
                vec![attachments::Upload {
                    name: "追加.txt".into(),
                    mime: "text/plain".into(),
                    data: "source-opt-in".into(),
                }],
                false,
            )
            .unwrap();
        let mut roots = d
            .launch_for(None, "example", "explicit attachment", batch)
            .unwrap();
        assert_eq!(
            roots
                .iter()
                .filter(|job| job.input.contains("source-opt-in"))
                .count(),
            1
        );
        finish(&mut d, roots.pop().unwrap(), "c");
        let mut join = finish(&mut d, roots.pop().unwrap(), "d");
        assert!(join[0].input.contains("source-opt-in"));
        finish(&mut d, join.pop().unwrap(), "done");

        assert!(d.runs.is_empty());
        let removed = d
            .data
            .chats
            .iter()
            .flat_map(|c| &c.messages)
            .flat_map(|m| m.files.clone())
            .collect();
        d.remove_files(removed);
        fs::remove_dir_all(d.attachment_dir()).unwrap();
        clean(path);
    }
    #[test]
    fn parallel_join_and_followup_use_frozen_context() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].steps[2].note = "join instruction".into();
        d.data.library.flows[0].steps[2].include_question = true;
        let mut roots = d.launch("example", "original").unwrap();
        assert_eq!(roots.len(), 2);
        assert_eq!(d.runs.values().next().unwrap().branches.len(), 2);
        assert!(d.launch("example", "duplicate").is_err());
        assert!(finish(&mut d, roots.pop().unwrap(), "design-output").is_empty());
        let mut join = finish(&mut d, roots.pop().unwrap(), "plan-output");
        assert_eq!(join.len(), 1);
        let job = join.pop().unwrap();
        for expected in [
            "join instruction",
            "original",
            "plan-output",
            "design-output",
        ] {
            assert!(job.input.contains(expected));
        }
        assert!(finish(&mut d, job, "final answer").is_empty());
        assert!(d.runs.is_empty());
        let mut d = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        mock(&mut d, &path);
        d.data.library = Library::default();
        let roots = d.launch("example", "follow-up").unwrap();
        assert_eq!(roots.len(), 2);
        for j in &roots {
            assert!(
                j.input.contains("original")
                    && j.input.contains("final answer")
                    && j.input.contains("follow-up")
            );
            assert!(!j.input.contains("plan-output"));
        }
        assert_eq!(d.data.chats.len(), 1);
        assert_eq!(d.data.chats[0].messages.len(), 4);
        d.stop_all();
        assert!(d.runs.is_empty());
        for mut j in roots {
            drop(j.child.stdin.take());
            j.child.wait().unwrap();
        }
        let mut d = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        mock(&mut d, &path);
        assert!(
            d.data.chats[0].messages[3].nodes[..2]
                .iter()
                .all(|n| n.status == Status::Stopped)
        );
        let id = d.data.active.clone().unwrap();
        let jobs = d.retry(&id).unwrap();
        assert_eq!(jobs.len(), 2);
        d.stop_all();
        for mut j in jobs {
            drop(j.child.stdin.take());
            j.child.wait().unwrap();
        }
        clean(path);
    }
    #[test]
    fn economy_context_sends_full_request_once_and_caps_upstream_handoffs() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].context_mode = ContextMode::Economy;
        let question = "Q".repeat(18_000);
        let mut roots = d.launch("example", &question).unwrap();
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().all(|job| job.input.contains(&question)));
        finish(&mut d, roots.pop().unwrap(), &"B".repeat(26_000));
        let mut join = finish(&mut d, roots.pop().unwrap(), &"A".repeat(26_000));
        let handoff = join.pop().unwrap();
        assert!(handoff.input.chars().count() < 14_000);
        assert!(handoff.input.contains("中间省略约"));
        assert!(!handoff.input.contains(&question));
        assert_eq!(
            d.data.chats[0].messages.last().unwrap().nodes[2].input_chars,
            handoff.input.chars().count()
        );
        finish(&mut d, handoff, "first final");

        let mut roots = d.launch("example", "follow-up").unwrap();
        assert!(roots.iter().all(|job| job.input.contains("历史用户：")));
        assert!(roots.iter().all(|job| job.input.contains("follow-up")));
        finish(&mut d, roots.pop().unwrap(), "left result");
        let mut join = finish(&mut d, roots.pop().unwrap(), "right result");
        assert!(!join[0].input.contains("历史用户："));
        assert!(!join[0].input.contains("follow-up"));
        assert!(join[0].input.contains("left result") || join[0].input.contains("right result"));
        finish(&mut d, join.pop().unwrap(), "second final");
        clean(path);
    }

    #[test]
    fn compact_context_preserves_both_ends_and_stays_within_character_budget() {
        let text = format!("开头{}结尾", "中".repeat(100));
        let compact = compact_context(&text, 48);
        assert!(compact.chars().count() <= 48);
        assert!(compact.starts_with("开头"));
        assert!(compact.ends_with("结尾"));
        assert!(compact.contains("中间省略约"));
    }

    #[test]
    fn partial_failure_only_retries_unfinished_nodes() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        let mut roots = d.launch("example", "test").unwrap();
        assert!(finish(&mut d, roots.pop().unwrap(), "").is_empty());
        assert!(!d.runs.is_empty());
        assert!(finish(&mut d, roots.pop().unwrap(), "kept").is_empty());
        assert!(d.runs.is_empty());
        let mut d = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        mock(&mut d, &path);
        let id = d.data.active.clone().unwrap();
        let mut retry = d.retry(&id).unwrap();
        assert_eq!(retry.len(), 1);
        let j = retry.pop().unwrap();
        assert!(!j.input.contains("kept"));
        let mut ready = finish(&mut d, j, "fixed");
        let join = ready.pop().unwrap();
        assert!(join.input.contains("fixed") && join.input.contains("kept"));
        finish(&mut d, join, "ok");
        assert!(d.retry(&id).is_err());
        clean(path);
    }
    #[test]
    fn workflow_queue_waits_for_review_and_injects_project_memory() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].steps[2].review = true;
        d.data.projects[0].memory = "只使用本地假数据".into();
        let mut jobs = d.launch("example", "first").unwrap();
        let id = d.data.active.clone().unwrap();
        let context = d.data.chats[0].workflow.as_ref().unwrap().context_mode;
        let turn = d.data.chats[0].messages[1].progress.started;
        assert!(jobs.iter().all(|j| j.input.contains("只使用本地假数据")));
        d.enqueue(
            &id,
            "second".into(),
            Batch::default(),
            crate::Access::ReadOnly,
            None,
            Some(context),
        )
        .unwrap();
        finish(&mut d, jobs.pop().unwrap(), "one");
        let mut join = finish(&mut d, jobs.pop().unwrap(), "two");
        assert!(join[0].input.contains("只使用本地假数据"));
        finish(&mut d, join.pop().unwrap(), "ok");
        assert!(d.advance(&id, false).is_err());
        let node = d.data.library.flows[0].steps[2].id.clone();
        d.decide(&id, turn, &node, Decision::Approve, None).unwrap();
        let mut second = d.advance(&id, false).unwrap();
        assert_eq!(second.len(), 2);
        assert!(d.data.chats[0].queue.is_empty());
        assert_eq!(d.data.chats[0].messages[2].text, "second");
        finish(&mut d, second.pop().unwrap(), "one");
        let mut join = finish(&mut d, second.pop().unwrap(), "two");
        finish(&mut d, join.pop().unwrap(), "ok");
        let _ = fs::remove_file(path.with_extension("js"));
        let _ = fs::remove_file(path);
    }
    #[test]
    fn review_round_trip_and_final_approval() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        for step in &mut d.data.library.flows[0].steps {
            step.review = true;
        }
        let mut jobs = d.launch("example", "question").unwrap();
        let id = d.data.active.clone().unwrap();
        let turn = d.data.chats[0].messages[1].progress.started;
        finish(&mut d, jobs.pop().unwrap(), "sibling");
        assert!(
            d.decide(&id, turn, "design", Decision::Approve, None)
                .is_err()
        );
        assert!(finish(&mut d, jobs.pop().unwrap(), "draft").is_empty());
        assert!(d.runs.is_empty());
        let mut d = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        mock(&mut d, &path);
        assert!(d.launch("example", "skip").is_err());
        assert!(d.retry(&id).is_err());
        assert!(
            d.decide(&id, turn + 1, "plan", Decision::Approve, None)
                .is_err()
        );
        assert!(
            d.decide(&id, turn, "plan", Decision::Approve, Some("  ".into()))
                .is_err()
        );
        assert!(
            d.decide(&id, turn, "plan", Decision::Approve, Some("edited".into()))
                .unwrap()
                .is_empty()
        );
        assert!(
            d.decide(&id, turn, "plan", Decision::Approve, None)
                .is_err()
        );
        let mut jobs = d
            .decide(&id, turn, "design", Decision::Approve, None)
            .unwrap();
        assert_eq!(jobs.len(), 1);
        let j = jobs.pop().unwrap();
        assert!(
            j.input.contains("edited") && j.input.contains("sibling") && !j.input.contains("draft")
        );
        finish(&mut d, j, "candidate");
        assert!(d.data.chats[0].messages[1].text.is_empty());
        assert!(
            d.decide(&id, turn, "review", Decision::Approve, Some("final".into()))
                .unwrap()
                .is_empty()
        );
        let m = &d.data.chats[0].messages[1];
        assert_eq!(m.text, "final");
        assert_eq!(m.nodes[0].original.as_deref(), Some("draft"));
        assert_eq!(m.nodes[2].original.as_deref(), Some("candidate"));
        clean(path);
    }
    #[test]
    fn cancellation_and_failure_cannot_bypass_review() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].steps[0].review = true;
        let mut jobs = d.launch("example", "test").unwrap();
        let id = d.data.active.clone().unwrap();
        let turn = d.data.chats[0].messages[1].progress.started;
        finish(&mut d, jobs.pop().unwrap(), "");
        finish(&mut d, jobs.pop().unwrap(), "pending");
        assert!(
            d.decide(&id, turn, "plan", Decision::Cancel, None)
                .unwrap()
                .is_empty()
        );
        assert!(d.data.chats[0].messages[1].error.is_some());
        let mut jobs = d.retry(&id).unwrap();
        assert_eq!(jobs.len(), 2);
        finish(&mut d, jobs.pop().unwrap(), "ok");
        assert!(finish(&mut d, jobs.pop().unwrap(), "draft").is_empty());
        let mut jobs = d
            .decide(&id, turn, "plan", Decision::Approve, None)
            .unwrap();
        assert_eq!(jobs.len(), 1);
        finish(&mut d, jobs.pop().unwrap(), "approved");
        clean(path);
    }
    #[test]
    fn fork_preserves_source_reuses_sibling_and_keeps_shared_files_alive() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        d.data.library.flows[0].steps[2].include_question = true;
        d.data.library.flows[0].steps[2].include_attachments = true;
        let batch = d
            .prepare(
                vec![attachments::Upload {
                    name: "a.txt".into(),
                    mime: "text/plain".into(),
                    data: "shared-578".into(),
                }],
                false,
            )
            .unwrap();
        let mut jobs = d.launch_with("example", "q", batch).unwrap();
        let id = d.data.active.clone().unwrap();
        finish(&mut d, jobs.pop().unwrap(), "independent");
        let mut join = finish(&mut d, jobs.pop().unwrap(), "old");
        finish(&mut d, join.pop().unwrap(), "old-answer");
        let mut jobs = d.launch("example", "future-turn").unwrap();
        finish(&mut d, jobs.pop().unwrap(), "x");
        let mut join = finish(&mut d, jobs.pop().unwrap(), "y");
        finish(&mut d, join.pop().unwrap(), "later");
        assert!(d.fork_node(&id, 0, "plan", String::new()).is_err());
        let mut jobs = d.fork_node(&id, 1, "plan", "revise-42".into()).unwrap();
        assert_eq!(jobs.len(), 1);
        assert!(
            jobs[0].input.contains("shared-578")
                && jobs[0].input.contains("revise-42")
                && !jobs[0].input.contains("future-turn")
        );
        assert_eq!(d.data.chats[0].messages.len(), 2);
        assert!(d.data.chats[0].messages[1].nodes[1].reused);
        let source = d.data.chats.remove(1);
        assert_eq!(source.messages[1].text, "old-answer");
        let files = source.messages[0].files.clone();
        d.remove_files(files.clone());
        let mut join = finish(&mut d, jobs.pop().unwrap(), "revised");
        assert_eq!(join.len(), 1);
        assert!(
            join[0].input.contains("shared-578")
                && join[0].input.contains("independent")
                && join[0].input.contains("revised")
                && !join[0].input.contains("revise-42")
        );
        finish(&mut d, join.pop().unwrap(), "new-answer");
        d.data.chats.clear();
        d.remove_files(files);
        fs::remove_dir(d.attachment_dir()).unwrap();
        clean(path);
    }
    #[test]
    fn fanout_limit_and_single_join() {
        let (mut d, path) = setup();
        mock(&mut d, &path);
        let steps = &mut d.data.library.flows[0].steps;
        steps[2].inputs.clear();
        steps.remove(1);
        for i in 0..6 {
            let mut s = steps[0].clone();
            s.id = format!("fork{i}");
            s.inputs = vec!["plan".into()];
            steps[1].inputs.push(s.id.clone());
            steps.push(s);
        }
        let mut jobs = d.launch("example", "test").unwrap();
        assert_eq!(jobs.len(), 1);
        jobs = finish(&mut d, jobs.pop().unwrap(), "root result");
        assert_eq!(jobs.len(), 4);
        for _ in 0..6 {
            let j = jobs.pop().unwrap();
            assert!(j.input.contains("root result"));
            jobs.extend(finish(&mut d, j, "branch result"));
            assert!(jobs.len() <= 4);
        }
        assert_eq!(jobs.len(), 1);
        let j = jobs.pop().unwrap();
        assert_eq!(j.input.matches("branch result").count(), 6);
        assert!(!j.input.contains("root result"));
        finish(&mut d, j, "done");
        clean(path);
    }
    #[test]
    #[ignore = "Uses two real Codex requests in separate sessions"]
    fn real_role_handoff() {
        let (mut desk, path) = setup();
        let tool = desk.tools.iter().find(|t| t.id == Agent::Codex).unwrap();
        let cat = Catalog::load(tool, &desk.data.cwd);
        let chosen = cat.current.clone().unwrap();
        desk.catalogs.insert(Agent::Codex, cat);
        let token = format!("TIDE-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        let lib = &mut desk.data.library;
        lib.flows[0].steps.truncate(2);
        lib.flows[0].steps[1].inputs = vec!["plan".into()];
        lib.roles[0].duty = format!("只输出以下测试码，原样输出不带标点：{token}");
        lib.roles[1].duty = "只回复上一角色输出的测试码，原样输出不带标点。".into();
        for (i, effort) in ["low", "medium"].into_iter().enumerate() {
            lib.roles[i].selection = Selection {
                model: Some(chosen.clone()),
                effort: Some(effort.into()),
            };
        }
        let mut jobs = desk
            .launch("example", "完成交接测试，不要使用工具")
            .unwrap();
        let mut sessions = vec![];
        while let Some(Job {
            access,
            child,
            input,
            cwd,
            selection,
            images,
            index,
            ..
        }) = jobs.pop()
        {
            let mut text = String::new();
            let mut session = None;
            crate::stream::run(
                child,
                crate::stream::Request {
                    access,
                    cwd,
                    settings: selection,
                    images,
                    session: None,
                    text: input,
                },
                |turn| {
                    text.clone_from(&turn.text);
                    session.clone_from(&turn.session);
                    true
                },
            )
            .unwrap();
            assert_eq!(text.trim(), token);
            sessions.push(session.unwrap());
            let id = desk.data.active.clone().unwrap();
            desk.running_chat(&id)
                .unwrap()
                .messages
                .last_mut()
                .unwrap()
                .nodes[index.unwrap()]
            .text = text;
            jobs = desk.complete_node(&id, index.unwrap(), None);
        }
        assert_eq!(sessions.len(), 2);
        assert_ne!(sessions[0], sessions[1]);
        let loaded = Desktop::load(path.clone(), std::env::temp_dir()).unwrap();
        let chat = &loaded.data.chats[0];
        assert_eq!(chat.messages.len(), 2);
        assert!(
            chat.messages
                .iter()
                .all(|m| !m.pending && m.error.is_none())
        );
        assert_eq!(chat.messages[1].text.trim(), token);
        fs::remove_file(path).unwrap();
    }
}
