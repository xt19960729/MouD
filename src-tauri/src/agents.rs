use crate::catalog::Selection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Codex,
    Claude,
    Gemini,
}

#[derive(Serialize, Clone)]
pub struct Tool {
    pub id: Agent,
    pub path: Option<PathBuf>,
    #[serde(skip)]
    node: Option<PathBuf>,
}

pub fn discover() -> Vec<Tool> {
    let mut dirs = Vec::new();
    if let Some(home) = env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    dirs.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|d| d.is_absolute()),
    );
    if let Some(dir) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(dir).join("npm"));
    }
    let node = dirs
        .iter()
        .map(|d| d.join("node.exe"))
        .find(|p| p.is_file());
    [
      (Agent::Codex,"codex.exe","@openai/codex/bin/codex.js"),
      (Agent::Claude,"claude.exe","@anthropic-ai/claude-code/cli.js"),
      (Agent::Gemini,"gemini.exe","@google/gemini-cli/dist/index.js"),
    ].into_iter().map(|(id,exe,js)|{
        let path=dirs.iter().find_map(|dir| {
            let file=dir.join(exe);
            if file.is_file() { return Some(file); }
            if id==Agent::Codex {
              let vendor=dir.join("node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc");
              for binary in ["bin/codex.exe", "codex/codex.exe"] {
                if vendor.join(binary).is_file() { return Some(vendor.join(binary)); }
              }
            }
            let entry=dir.join("node_modules").join(js);
            (node.is_some() && entry.is_file()).then_some(entry)
        });
        Tool{id,path,node:node.clone()}
    }).collect()
}

fn args(agent: Agent, session: Option<&str>, selection: &Selection) -> Result<Vec<String>, String> {
    if session.is_some_and(|id| {
        id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return Err("会话标识无效，请新建对话。".into());
    }
    let base = match agent {
        Agent::Codex => vec![
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--json",
        ],
        Agent::Claude => vec![
            "-p",
            "--include-partial-messages",
            "--verbose",
            "--output-format",
            "stream-json",
            "--permission-mode",
            "plan",
        ],
        Agent::Gemini => vec!["--output-format", "stream-json", "--approval-mode", "plan"],
    };
    let mut args: Vec<String> = base.into_iter().map(String::from).collect();
    selection.append_args(agent, &mut args)?;
    if let Some(id) = session {
        args.extend([
            if agent == Agent::Codex {
                "resume"
            } else {
                "--resume"
            }
            .to_owned(),
            id.to_owned(),
        ]);
    }
    if agent == Agent::Codex {
        args.push("-".into());
    }
    Ok(args)
}

impl Tool {
    pub fn command(&self, cwd: &Path) -> Result<Command, String> {
        let path = self
            .path
            .as_ref()
            .ok_or("未检测到此智能体，请检查安装后重新检测。")?;
        let mut cmd = if path.extension().is_some_and(|ext| ext == "js") {
            let mut c = Command::new(self.node.as_ref().ok_or("未找到 Node.js")?);
            c.arg(path);
            c
        } else {
            Command::new(path)
        };
        for (key, _) in env::vars_os() {
            let k = key.to_string_lossy();
            if k.starts_with("CODEX_") && k != "CODEX_HOME" && k != "CODEX_API_KEY" {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(cwd)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(cmd)
    }
    #[cfg(test)]
    pub fn start(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
    ) -> Result<Child, String> {
        self.start_with(cwd, session, selection, &[])
    }
    pub fn start_with(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
        images: &[(String, PathBuf)],
    ) -> Result<Child, String> {
        self.with_inputs(cwd, session, selection, images)?
            .spawn()
            .map_err(|e| format!("无法启动智能体：{e}"))
    }
    pub fn with_inputs(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
        images: &[(String, PathBuf)],
    ) -> Result<Command, String> {
        let mut cmd = self.command(cwd)?;
        let mut params = args(self.id, session, selection)?;
        if !images.is_empty() {
            match self.id {
                Agent::Codex => {
                    params.pop(); // Insert before stdin marker; end variadic image arguments explicitly.
                    cmd.args(params);
                    for (_, path) in images {
                        cmd.arg("--image").arg(path);
                    }
                    cmd.args(["--", "-"]);
                }
                Agent::Claude => {
                    cmd.args(params).args(["--input-format", "stream-json"]);
                }
                Agent::Gemini => return Err("Gemini 暂不支持图片附件。".into()),
            }
        } else {
            cmd.args(params);
        }
        Ok(cmd)
    }
}

pub fn terminate(pid: u32) {
    let root = env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let _ = Command::new(PathBuf::from(root).join("System32/taskkill.exe"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(0x08000000)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[derive(Default)]
pub struct Turn {
    pub progress: crate::stream::Progress,
    claude_base: Option<usize>,
    pub session: Option<String>,
    pub text: String,
    pub error: Option<String>,
    pub complete: bool,
    pub status: &'static str,
}

impl Turn {
    // Only publish assistant text, never raw tool results or reasoning events.
    pub fn accept(&mut self, agent: Agent, line: &str) {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let t = e["type"].as_str().unwrap_or("");
        if let Some(id) = e[if agent == Agent::Codex {
            "thread_id"
        } else {
            "session_id"
        }]
        .as_str()
        {
            self.session = Some(id.into());
            if self.status.is_empty() {
                self.status = "正在思考…";
            }
        }
        let item = &e["item"];
        match (agent, t) {
            (Agent::Codex, "item.started") if item["type"] == "command_execution" => {
                self.status = "正在检查项目…"
            }
            (Agent::Codex, "item.completed") if item["type"] == "agent_message" => {
                self.add(item["text"].as_str())
            }
            (Agent::Codex, "turn.completed") => {
                self.complete = true;
                self.error = None;
            }
            (Agent::Codex, "turn.failed" | "error") => {
                self.status = "正在重新连接…";
                self.error = Some(
                    e["error"]["message"]
                        .as_str()
                        .or(e["message"].as_str())
                        .unwrap_or("连接失败")
                        .into(),
                );
            }
            (Agent::Claude, "stream_event") => {
                let event = &e["event"];
                match event["type"].as_str() {
                    Some("content_block_start") if event["content_block"]["type"] == "text" => {
                        self.claude_base.get_or_insert(self.text.len());
                        self.add(Some(event["content_block"]["text"].as_str().unwrap_or("")));
                    }
                    Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                        self.claude_base.get_or_insert(self.text.len());
                        self.text
                            .push_str(event["delta"]["text"].as_str().unwrap_or(""));
                        self.status = "正在回复…";
                    }
                    _ => {}
                }
            }
            (Agent::Claude, "assistant") => {
                if let Some(content) = e["message"]["content"].as_array() {
                    for p in content {
                        if p["type"] == "text" {
                            if let Some(base) = self.claude_base.take() {
                                self.text.truncate(base);
                            }
                            self.add(p["text"].as_str());
                            self.status = "正在回复…";
                        } else if p["type"] == "tool_use" {
                            self.status = "正在调用工具…";
                            self.progress.event(
                                p["id"].as_str().unwrap_or(""),
                                "tool",
                                "调用工具",
                                "running",
                                p["name"].as_str().unwrap_or("").chars().take(80).collect(),
                            );
                        }
                    }
                }
            }
            (Agent::Claude, "user") => {
                if let Some(parts) = e["message"]["content"].as_array() {
                    for p in parts {
                        if p["type"] == "tool_result" {
                            let id = p["tool_use_id"].as_str().unwrap_or("");
                            self.progress.tool_result(id, p["is_error"] == true);
                            self.status = "正在整理结果…";
                        }
                    }
                }
            }
            (Agent::Claude, "result") => {
                self.complete = e["is_error"] != true;
                if !self.complete {
                    self.error = Some(
                        e["result"]
                            .as_str()
                            .or(e["errors"][0].as_str())
                            .unwrap_or("Claude Code 调用失败")
                            .into(),
                    );
                } else if self.text.is_empty() {
                    self.add(e["result"].as_str());
                }
            }
            (Agent::Gemini, "tool_use") => {
                self.status = "正在调用工具…";
                self.progress.event(
                    e["tool_id"].as_str().unwrap_or(""),
                    "tool",
                    "调用工具",
                    "running",
                    e["tool_name"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(80)
                        .collect(),
                );
            }
            (Agent::Gemini, "tool_result") => {
                self.progress
                    .tool_result(e["tool_id"].as_str().unwrap_or(""), e["status"] == "error");
                self.status = "正在整理结果…";
            }
            (Agent::Gemini, "message") if e["role"] == "assistant" => {
                self.status = "正在回复…";
                self.text.push_str(e["content"].as_str().unwrap_or(""))
            }
            (Agent::Gemini, "result") => {
                self.complete = e["status"] == "success";
                if !self.complete {
                    self.error = Some(
                        e["error"]["message"]
                            .as_str()
                            .unwrap_or("Gemini CLI 调用失败")
                            .into(),
                    );
                }
            }
            _ => {}
        }
    }
    fn add(&mut self, text: Option<&str>) {
        if let Some(text) = text {
            if !self.text.is_empty() {
                self.text.push_str("\n\n");
            }
            self.text.push_str(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn applies_overrides_on_both_new_and_resumed_turns() {
        let choice = Selection {
            model: Some("local/test-2".into()),
            effort: Some("high".into()),
        };
        for session in [None, Some("test-session")] {
            let cli = args(Agent::Codex, session, &choice).unwrap();
            assert!(cli.windows(2).any(|w| w == ["--model", "local/test-2"]));
            assert!(
                cli.windows(2)
                    .any(|w| w == ["-c", r#"model_reasoning_effort="high""#])
            );
            assert!(cli.windows(2).any(|w| w == ["--sandbox", "read-only"]));
            assert_eq!(cli.iter().any(|a| a == "resume"), session.is_some());
            let cli = args(Agent::Claude, session, &choice).unwrap();
            assert!(cli.windows(2).any(|w| w == ["--effort", "high"]));
            assert!(args(Agent::Gemini, session, &choice).is_err());
            let cli = args(
                Agent::Gemini,
                session,
                &Selection {
                    model: choice.model.clone(),
                    effort: None,
                },
            )
            .unwrap();
            assert!(cli.windows(2).any(|w| w == ["--model", "local/test-2"]));
        }
    }
    #[test]
    fn handles_all_protocols() {
        for (agent, input) in [
            (
                Agent::Codex,
                r#"{"type":"thread.started","thread_id":"abc"}
{"type":"item.completed","item":{"type":"reasoning","text":"ignored"}}
{"type":"item.completed","item":{"type":"agent_message","text":"你好"}}
{"type":"turn.completed"}"#,
            ),
            (
                Agent::Claude,
                r#"{"type":"result","session_id":"abc","result":"你好"}"#,
            ),
            (
                Agent::Gemini,
                r#"{"type":"init","session_id":"abc"}
{"type":"message","role":"assistant","content":"你"}
{"type":"message","role":"assistant","content":"好"}
{"type":"result","status":"success"}"#,
            ),
        ] {
            let mut turn = Turn::default();
            for l in input.lines() {
                turn.accept(agent, l);
            }
            assert_eq!(turn.text, "你好");
            assert!(turn.complete);
            assert!(
                args(agent, turn.session.as_deref(), &Selection::default())
                    .unwrap()
                    .contains(&"abc".to_owned())
            );
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "Uses two real Codex requests with the configured provider"]
fn codex_resume_round_trip() {
    use std::io::Write;
    let tools = discover();
    let tool = tools.iter().find(|t| t.id == Agent::Codex).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let catalog = crate::catalog::Catalog::load(tool, &cwd);
    let model = catalog.current.as_ref().expect("configured model");
    let mut selection = Selection {
        model: Some(model.clone()),
        effort: None,
    };
    let token = format!("TIDE-{}", &uuid::Uuid::new_v4().to_string()[..8]);
    let mut session = None;
    for input in [
        format!("不要调用工具。请记住测试代号 {token}，只回复 OK。"),
        String::from("不要调用工具。只回复我刚才的测试代号，不要添加标点。"),
    ] {
        selection.effort = Some(if session.is_some() { "medium" } else { "low" }.into());
        let resolved = catalog.resolve(Agent::Codex, &selection).unwrap();
        let mut child = tool.start(&cwd, session.as_deref(), &resolved).unwrap();
        writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
        let output = child.wait_with_output().unwrap();
        let mut turn = Turn::default();
        for l in String::from_utf8_lossy(&output.stdout).lines() {
            turn.accept(Agent::Codex, l);
        }
        assert!(turn.complete, "{:?}", turn.error);
        if session.is_some() {
            assert_eq!(session, turn.session);
            assert_eq!(turn.text.trim(), token);
        }
        assert!(turn.session.is_some());
        println!("Codex test thread: {}", turn.session.as_ref().unwrap());
        session = turn.session;
    }
}
