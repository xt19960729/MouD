//! Ordinary Codex chats use one stdio app-server per turn. Only public, typed events cross the UI boundary.
use crate::{
    agents::{self, Access, Turn},
    catalog::Selection,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::Child,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Progress {
    pub copied: bool,
    pub model: Option<String>,
    pub usage: Option<u64>,
    pub cumulative: Option<u64>,
    pub started: u64,
    pub elapsed: u64,
    pub events: Vec<Activity>,
    pub plan: Vec<PlanStep>,
    pub tokens: Option<u64>,
    pub context: Option<u64>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Activity {
    id: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub detail: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct PlanStep {
    pub step: String,
    pub status: String,
}
impl Progress {
    pub fn tool_result(&mut self, id: &str, failed: bool) {
        if let Some(e) = self.events.iter_mut().find(|e| e.id == id) {
            e.state = if failed { "failed" } else { "done" }.into();
        }
    }
    pub fn event(&mut self, id: &str, kind: &str, title: &str, state: &str, detail: String) {
        let event = Activity {
            id: id.into(),
            kind: kind.into(),
            title: title.into(),
            state: state.into(),
            detail,
        };
        if let Some(old) = self.events.iter_mut().find(|e| e.id == id) {
            *old = event
        } else {
            if self.events.len() >= 100 {
                self.events.remove(0);
            }
            self.events.push(event)
        }
    }
    pub fn finish(&mut self, now: u64) {
        if self.started != 0 {
            self.elapsed = now.saturating_sub(self.started)
        }
        for e in &mut self.events {
            if e.state == "running" {
                e.state = "stopped".into()
            }
        }
    }
}

pub struct Request {
    pub access: Access,
    pub cwd: PathBuf,
    pub session: Option<String>,
    pub settings: Selection,
    pub text: String,
    pub images: Vec<(String, String)>,
}
impl Request {
    fn thread_request(&self) -> Value {
        let mut params = json!({"cwd":self.cwd,"approvalPolicy":"never","sandbox":self.access.mode(),"model":self.settings.model});
        let method = if let Some(id) = &self.session {
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            "thread/resume"
        } else {
            "thread/start"
        };
        json!({"id":2,"method":method,"params":params})
    }
    fn start(&self, id: &str) -> Value {
        let mut input = vec![json!({"type":"text","text":self.text})];
        for (mime, data) in &self.images {
            input.push(json!({"type":"image","url":format!("data:{mime};base64,{data}")}));
        }
        let policy = match self.access {
            Access::ReadOnly => json!({"type":"readOnly","networkAccess":false}),
            Access::WorkspaceWrite => json!({"type":"workspaceWrite","writableRoots":[self.cwd],
               "networkAccess":false,"excludeTmpdirEnvVar":true,"excludeSlashTmp":true}),
        };
        json!({"id":3,"method":"turn/start","params":{"threadId":id,"input":input,"cwd":self.cwd,
            "model":self.settings.model,"effort":self.settings.effort,"approvalPolicy":"never","sandboxPolicy":policy}})
    }
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn short(v: &Value) -> String {
    string(v)
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}
fn tool_info(item: &Value) -> Option<(&'static str, String)> {
    Some(match string(&item["type"]) {
        "commandExecution" => {
            let a = &item["commandActions"][0];
            let (label, mut info) = match string(&a["type"]) {
                "read" => ("读取文件", short(&a["name"])),
                "listFiles" => ("查看目录", String::new()),
                "search" => ("搜索项目", String::new()),
                _ => ("执行命令", String::new()),
            };
            if let Some(code) = item["exitCode"].as_i64() {
                if !info.is_empty() {
                    info.push_str(" · ")
                }
                info.push_str(&format!("退出码 {code}"));
            }
            if let Some(ms) = item["durationMs"].as_u64() {
                info.push_str(&format!(" · {:.1} 秒", ms as f64 / 1000.))
            }
            (label, info)
        }
        "fileChange" => {
            let n = item["changes"].as_array().map_or(0, Vec::len);
            let path = string(&item["changes"][0]["path"]);
            let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
            let mut detail: String = name.chars().filter(|c| !c.is_control()).take(100).collect();
            if n > 1 {
                detail.push_str(&format!(" 等 {n} 个文件"));
            }
            ("写入文件", detail)
        }
        "mcpToolCall" | "dynamicToolCall" | "collabAgentToolCall" => {
            ("调用工具", short(&item["tool"]))
        }
        "webSearch" => ("搜索网页", String::new()),
        "imageView" => ("查看图片", String::new()),
        "contextCompaction" => ("整理上下文", String::new()),
        "plan" => ("制定计划", String::new()),
        _ => return None,
    })
}
#[derive(Default)]
struct Stream {
    resumed: bool,
    turn: Turn,
    turn_id: String,
    parts: Vec<Part>,
}
#[derive(Default)]
struct Part {
    id: String,
    text: String,
    commentary: bool,
}
impl Stream {
    // A completed item is authoritative, not another delta. Providers may report its phase late.
    fn message(&mut self, id: &str, text: &str, phase: &str, delta: bool, done: bool) {
        let i = self
            .parts
            .iter()
            .position(|p| p.id == id)
            .unwrap_or_else(|| {
                self.parts.push(Part {
                    id: id.into(),
                    ..Default::default()
                });
                self.parts.len() - 1
            });
        let last = i + 1 == self.parts.len();
        let p = &mut self.parts[i];
        // The usual case is a new fragment for the last answer. Avoid rebuilding all prior text.
        if delta && last && !p.commentary {
            if !text.is_empty() && p.text.is_empty() && !self.turn.text.is_empty() {
                self.turn.text.push_str("\n\n");
            }
            p.text.push_str(text);
            self.turn.text.push_str(text);
            self.turn.status = "正在回复…";
            return;
        }
        if phase == "commentary" {
            p.commentary = true
        }
        if delta {
            p.text.push_str(text)
        } else if !text.is_empty() {
            p.text = text.to_string()
        }
        if p.commentary {
            self.turn.progress.event(
                id,
                "note",
                "进度说明",
                if done { "done" } else { "running" },
                p.text.clone(),
            );
        }
        self.turn.text = self
            .parts
            .iter()
            .filter(|p| !p.commentary && !p.text.is_empty())
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        self.turn.status = if done {
            "正在处理…"
        } else if self.parts[i].commentary {
            "正在更新进度…"
        } else {
            "正在回复…"
        };
    }
    fn event(&mut self, method: &str, p: &Value) -> Result<bool, String> {
        if p["threadId"].as_str() != self.turn.session.as_deref() {
            return Ok(false);
        }
        if let Some(id) = p["turnId"].as_str().or(p["turn"]["id"].as_str()) {
            if !self.turn_id.is_empty() && self.turn_id != id {
                return Ok(false);
            }
        }
        let item = &p["item"];
        match method {
            "turn/started" => {
                self.turn.status = "正在思考…";
                self.turn_id = string(&p["turn"]["id"]).into();
            }
            "item/agentMessage/delta" => {
                self.message(string(&p["itemId"]), string(&p["delta"]), "", true, false)
            }
            "item/started" | "item/completed" => {
                let done = method == "item/completed";
                let id = string(&item["id"]);
                match string(&item["type"]) {
                    "agentMessage" => self.message(
                        id,
                        string(&item["text"]),
                        string(&item["phase"]),
                        false,
                        done,
                    ),
                    "reasoning" => {
                        if done {
                            return Ok(false);
                        }
                        self.turn.status = "正在思考…";
                    }
                    _ => {
                        let Some((title, detail)) = tool_info(item) else {
                            return Ok(false);
                        };
                        let failed = matches!(string(&item["status"]), "failed" | "declined")
                            || item["success"] == false
                            || item["exitCode"].as_i64().is_some_and(|c| c != 0);
                        self.turn.progress.event(
                            id,
                            "tool",
                            title,
                            if !done {
                                "running"
                            } else if failed {
                                "failed"
                            } else {
                                "done"
                            },
                            detail,
                        );
                        self.turn.status = if done {
                            "正在整理结果…"
                        } else {
                            "正在执行…"
                        };
                    }
                }
            }
            "turn/plan/updated" => {
                if let Ok(steps) = serde_json::from_value(p["plan"].clone()) {
                    self.turn.progress.plan = steps
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                self.turn.progress.tokens = usage["last"]["totalTokens"].as_u64();
                if let Some(total) = usage["total"]["totalTokens"].as_u64().filter(|n| *n > 0) {
                    let p = &mut self.turn.progress;
                    // A resumed thread's cumulative total includes previous turns.
                    p.usage = match p.cumulative {
                        None if !self.resumed => Some(total),
                        Some(old) if old <= total => p.usage.map(|v| v.saturating_add(total - old)),
                        _ => p.tokens.filter(|v| *v > 0),
                    };
                    p.cumulative = Some(total);
                    self.turn.reported_tokens = Some(total);
                }
                self.turn.progress.context = usage["modelContextWindow"].as_u64();
            }
            "error" => {
                if p["willRetry"] == true {
                    self.turn.status = "连接中断，正在重试…"
                } else {
                    return Err(problem(&p["error"]));
                }
            }
            "turn/completed" => {
                if p["turn"]["status"] != "completed" {
                    return Err(problem(&p["turn"]["error"]));
                }
                if self.turn.text.trim().is_empty() {
                    return Err("本轮结束，但没有收到文字回复。".into());
                }
                self.turn.complete = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
fn problem(v: &Value) -> String {
    v["message"]
        .as_str()
        .unwrap_or("Codex 请求未能完成，请重试。")
        .chars()
        .take(600)
        .collect()
}
fn write(out: &mut impl Write, msg: Value) -> Result<(), String> {
    writeln!(out, "{msg}")
        .and_then(|_| out.flush())
        .map_err(|_| "无法向 Codex 发送请求。".into())
}

// Limit high-frequency UI updates without delaying the first piece or losing the last one.
fn exchange(
    mut out: impl Write,
    rx: mpsc::Receiver<Value>,
    req: Request,
    mut update: impl FnMut(&Turn) -> bool,
) -> Result<(), String> {
    let mut stream = Stream {
        resumed: req.session.is_some(),
        ..Default::default()
    };
    let mut waiting = 1;
    let mut since = Instant::now();
    let mut painted = Instant::now();
    let mut dirty = false;
    write(
        &mut out,
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"tide","title":"Tide","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    loop {
        if dirty && painted.elapsed() >= Duration::from_millis(48) {
            if !update(&stream.turn) {
                return Err("已停止。".into());
            }
            dirty = false;
            painted = Instant::now();
        }
        if waiting != 0 && since.elapsed() > Duration::from_secs(45) {
            return Err("等待 Codex 初始化或确认请求超时。".into());
        }
        let v = match rx.recv_timeout(if dirty {
            Duration::from_millis(48).saturating_sub(painted.elapsed())
        } else {
            Duration::from_secs(1)
        }) {
            Ok(v) => v,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => {
                if dirty {
                    update(&stream.turn);
                }
                return Err(match waiting {
                    1 => "Codex 在初始化时退出，请检查运行目录写入权限及提供方配置。",
                    2 if req.session.is_some() => {
                        "Codex 未能恢复会话，请确认原会话在当前数据目录中可用。"
                    }
                    _ => "Codex 连接已关闭，未收到完整回复。请检查本机运行时和网络。",
                }
                .into());
            }
        };
        if let Some(method) = v["method"].as_str() {
            if !v["id"].is_null() {
                // Refuse server-initiated approvals and interactive requests, never silently grant access.
                write(
                    &mut out,
                    json!({"id":v["id"],"error":{"code":-32601,"message":"Tide does not approve elevated access"}}),
                )?;
                continue;
            }
            if waiting == 1 || waiting == 2 {
                continue;
            }
            let empty = stream.turn.text.is_empty();
            match stream.event(method, &v["params"]) {
                Ok(false) => continue,
                Err(e) => {
                    update(&stream.turn);
                    return Err(e);
                }
                Ok(true) => {}
            }
            if stream.turn.complete
                || (empty && !stream.turn.text.is_empty())
                || method != "item/agentMessage/delta"
            {
                if !update(&stream.turn) {
                    return Err("已停止。".into());
                }
                if stream.turn.complete {
                    return Ok(());
                }
                dirty = false;
                painted = Instant::now();
            } else {
                dirty = true
            }
        } else if waiting != 0 && v["id"] == waiting {
            if !v["error"].is_null() {
                return Err(problem(&v["error"]));
            }
            let result = &v["result"];
            match waiting {
                1 => {
                    write(&mut out, json!({"method":"initialized","params":{}}))?;
                    write(&mut out, req.thread_request())?;
                    stream.turn.status = if req.session.is_some() {
                        "正在恢复会话…"
                    } else {
                        "正在创建会话…"
                    };
                    waiting = 2;
                }
                2 => {
                    let id = result["thread"]["id"]
                        .as_str()
                        .ok_or("未收到 Codex 会话 ID。")?;
                    if req.session.as_deref().is_some_and(|s| s != id) {
                        return Err("Codex 返回了不同的会话。".into());
                    }
                    let expected = match req.access {
                        Access::ReadOnly => "readOnly",
                        Access::WorkspaceWrite => "workspaceWrite",
                    };
                    if result["sandbox"]["type"]
                        .as_str()
                        .is_some_and(|mode| mode != expected)
                    {
                        return Err(
                            "Codex 未使用所选工作区权限，已停止发送。请检查本机沙箱设置。".into(),
                        );
                    }
                    stream.turn.session = Some(id.into());
                    stream.turn.status = "正在提交问题…";
                    if !update(&stream.turn) {
                        return Err("已停止。".into());
                    }
                    write(&mut out, req.start(id))?;
                    waiting = 3;
                }
                _ => {
                    stream.turn_id = string(&result["turn"]["id"]).into();
                    stream.turn.status = "正在思考…";
                    waiting = 0;
                }
            }
            since = Instant::now();
            if !update(&stream.turn) {
                return Err("已停止。".into());
            }
        }
    }
}

pub fn run(
    mut child: Child,
    req: Request,
    update: impl FnMut(&Turn) -> bool,
) -> Result<(), String> {
    let stdout = child.stdout.take().unwrap();
    let stdin = child.stdin.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(128);
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&line) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let result = exchange(stdin, rx, req, update);
    // Dropping stdin normally shuts down the server. Bound shutdown if a helper ignores EOF.
    for _ in 0..35 {
        if child.try_wait().ok().flatten().is_some() {
            return result;
        }
        thread::sleep(Duration::from_millis(20));
    }
    if child.try_wait().ok().flatten().is_none() {
        agents::terminate(child.id());
        let _ = child.wait();
    }
    drop(reader);
    result
}
#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
