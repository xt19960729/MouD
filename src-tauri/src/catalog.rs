use crate::agents::{self, Agent, Tool};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::Stdio,
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
pub struct Selection {
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Default, Serialize)]
pub struct ModelInfo {
    text_only: bool,
    id: String,
    efforts: Vec<String>,
    default_effort: Option<String>,
}

#[derive(Clone, Default, Serialize)]
pub struct Catalog {
    pub current: Option<String>,
    configured_effort: Option<String>,
    models: Vec<ModelInfo>,
    notice: Option<String>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:/@+".contains(&c))
}
fn id(v: &Value) -> Option<String> {
    v.as_str().filter(|s| valid_id(s)).map(str::to_owned)
}

impl Selection {
    pub fn append_args(&self, agent: Agent, args: &mut Vec<String>) -> Result<(), String> {
        if let Some(model) = &self.model {
            if !valid_id(model) {
                return Err("模型 ID 格式无效。".into());
            }
            args.extend(["--model".into(), model.clone()]);
        }
        if let Some(level) = &self.effort {
            if !valid_id(level) {
                return Err("思考程度格式无效。".into());
            }
            match agent {
                Agent::Codex => {
                    args.extend(["-c".into(), format!("model_reasoning_effort=\"{level}\"")])
                }
                Agent::Claude => args.extend(["--effort".into(), level.clone()]),
                Agent::Gemini => return Err("Gemini CLI 暂不支持单独设置思考程度。".into()),
            }
        }
        Ok(())
    }
}

impl Catalog {
    pub fn text_only(&self, choice: &Selection) -> bool {
        let model = choice.model.as_ref().or(self.current.as_ref());
        self.models
            .iter()
            .any(|m| Some(&m.id) == model && m.text_only)
    }
    pub fn resolve(&self, agent: Agent, choice: &Selection) -> Result<Selection, String> {
        if choice.model.as_deref().is_some_and(|s| !valid_id(s)) {
            return Err("请填写有效的模型 ID。".into());
        }
        let mut resolved = choice.clone();
        let model = choice.model.as_ref().or(self.current.as_ref());
        let info = self.models.iter().find(|m| Some(&m.id) == model);
        if let Some(level) = &choice.effort {
            if !info.is_some_and(|m| m.efforts.contains(level)) {
                return Err("当前模型未提供此思考程度，请改为默认或刷新模型列表。".into());
            }
        }
        // A resumed Codex thread can otherwise inherit the previous turn's overrides.
        if agent == Agent::Codex {
            resolved.model = model.cloned();
            if let Some(info) = info {
                let configured = self
                    .configured_effort
                    .as_ref()
                    .filter(|v| info.efforts.contains(v));
                if resolved.effort.is_none() {
                    resolved.effort = if choice.model.is_none() {
                        configured.cloned()
                    } else {
                        None
                    }
                    .or_else(|| info.default_effort.clone());
                }
            }
        }
        Ok(resolved)
    }

    fn include_current(&mut self) {
        if let Some(current) = &self.current {
            if !self.models.iter().any(|m| &m.id == current) {
                self.models.insert(
                    0,
                    ModelInfo {
                        id: current.clone(),
                        ..Default::default()
                    },
                );
            }
        }
    }
    fn add_models(&mut self, agent: Agent, list: &Value) {
        for row in list.as_array().into_iter().flatten() {
            let Some(name) = id(if agent == Agent::Codex {
                &row["model"]
            } else {
                &row["value"]
            }) else {
                continue;
            };
            if row["hidden"] == true || self.models.iter().any(|m| m.id == name) {
                continue;
            }
            let mut efforts = vec![];
            let levels = if agent == Agent::Codex {
                &row["supportedReasoningEfforts"]
            } else {
                &row["supportedEffortLevels"]
            };
            for e in levels.as_array().into_iter().flatten() {
                if let Some(v) = id(if e.is_string() {
                    e
                } else {
                    &e["reasoningEffort"]
                }) {
                    if !efforts.contains(&v) {
                        efforts.push(v);
                    }
                }
            }
            let default_effort = id(&row["defaultReasoningEffort"]).filter(|v| efforts.contains(v));
            if row["isDefault"] == true && self.current.is_none() {
                self.current = Some(name.clone());
            }
            self.models.push(ModelInfo {
                text_only: row["inputModalities"]
                    .as_array()
                    .is_some_and(|m| !m.is_empty() && !m.iter().any(|v| v == "image")),
                id: name,
                efforts,
                default_effort,
            });
        }
    }

    pub fn load(tool: &Tool, cwd: &Path) -> Self {
        if tool.id == Agent::Gemini {
            let mut catalog = Self::default();
            if let Some(home) = std::env::var_os("USERPROFILE") {
                if let Some(settings) =
                    std::fs::read(Path::new(&home).join(".gemini/settings.json"))
                        .ok()
                        .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
                {
                    catalog.current = id(&settings["model"]["name"]);
                    if let Some(aliases) = settings["modelConfigs"]["aliases"].as_object() {
                        for key in aliases.keys().filter(|k| valid_id(k)) {
                            catalog.models.push(ModelInfo {
                                id: key.clone(),
                                ..Default::default()
                            });
                        }
                    }
                }
            }
            catalog.include_current();
            catalog.notice = Some("仅列出本机配置中的模型，也可输入模型 ID。".into());
            return catalog;
        }
        probe(tool, cwd).unwrap_or_else(|| Self {
            notice: Some("未读到模型列表，可刷新、使用默认设置或手动输入 ID。".into()),
            ..Default::default()
        })
    }
}

// Discovery uses only CLI metadata; never forward the raw config or subprocess logs to the UI.
fn probe(tool: &Tool, cwd: &Path) -> Option<Catalog> {
    let agent = tool.id;
    let mut cmd = tool.command(cwd).ok()?;
    match agent {
        Agent::Codex => {
            cmd.arg("app-server");
        }
        Agent::Claude => {
            cmd.args([
                "-p",
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--permission-mode",
                "plan",
                "--no-session-persistence",
            ]);
        }
        Agent::Gemini => return None,
    }
    let mut child = cmd.stderr(Stdio::null()).spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let cwd_string = cwd.to_string_lossy().into_owned();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(query(agent, cwd_string, stdin, stdout));
    });
    let result = rx.recv_timeout(Duration::from_secs(10));
    if result.is_err() && child.try_wait().ok().flatten().is_none() {
        agents::terminate(child.id());
    }
    for _ in 0..20 {
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    result.ok().flatten()
}

fn query(
    agent: Agent,
    cwd: String,
    mut stdin: impl Write,
    stdout: impl std::io::Read,
) -> Option<Catalog> {
    let mut send = |request: Value| writeln!(stdin, "{request}").ok();
    let mut lines = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter_map(|s| serde_json::from_str::<Value>(&s).ok());
    let mut cat = Catalog::default();
    if agent == Agent::Claude {
        send(
            json!({"type":"control_request","request_id":"tide","request":{"subtype":"initialize"}}),
        )?;
        let reply = lines
            .find(|v| v["type"] == "control_response" && v["response"]["request_id"] == "tide")?;
        let response = &reply["response"]["response"];
        cat.add_models(agent, &response["models"]);
    } else {
        send(
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"tide","title":"Tide","version":env!("CARGO_PKG_VERSION")}}}),
        )?;
        lines.find(|v| v["id"] == 1 && v["result"].is_object())?;
        send(json!({"method":"initialized","params":{}}))?;
        send(json!({"id":2,"method":"config/read","params":{"cwd":cwd}}))?;
        let reply = lines.find(|v| v["id"] == 2)?;
        let config = &reply["result"]["config"];
        cat.current = id(&config["model"]);
        cat.configured_effort = id(&config["model_reasoning_effort"]);
        let mut cursor = Value::Null;
        for request in 3..23 {
            send(
                json!({"id":request,"method":"model/list","params":{"limit":100,"cursor":cursor}}),
            )?;
            let reply = lines.find(|v| v["id"] == request)?;
            cat.add_models(agent, &reply["result"]["data"]);
            cursor = reply["result"]["nextCursor"].clone();
            if !cursor.is_string() {
                break;
            }
        }
    }
    cat.include_current();
    if cat.models.is_empty() {
        return None;
    }
    Some(cat)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_all_pages_and_respects_config_and_capabilities() {
        let lines = r#"{"id":1,"result":{}}
{"id":2,"result":{"config":{"model":"local-b","model_reasoning_effort":"medium","ignored":"not-for-ui"}}}
{"id":3,"result":{"data":[{"model":"local-a","inputModalities":["text"],"isDefault":true,"defaultReasoningEffort":"low","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}],"nextCursor":"page2"}}
{"method":"notification"}
{"id":4,"result":{"data":[{"model":"local-b","defaultReasoningEffort":"high","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"medium"}]}]}}"#;
        let mut requests = vec![];
        let cat = query(
            Agent::Codex,
            "C:/example".into(),
            &mut requests,
            lines.as_bytes(),
        )
        .unwrap();
        assert_eq!(cat.models.len(), 2);
        assert!(String::from_utf8(requests).unwrap().contains("page2"));
        assert!(!serde_json::to_string(&cat).unwrap().contains("not-for-ui"));
        let resolve = |s: &Selection| cat.resolve(Agent::Codex, s);
        let auto = resolve(&Selection::default()).unwrap();
        assert!(!cat.text_only(&auto));
        assert_eq!(auto.model.as_deref(), Some("local-b"));
        assert_eq!(auto.effort.as_deref(), Some("medium"));
        let mut choice = Selection {
            model: Some("local-a".into()),
            effort: Some("high".into()),
        };
        assert!(resolve(&choice).is_err());
        assert!(cat.text_only(&choice));
        choice.effort = None;
        assert_eq!(resolve(&choice).unwrap().effort.as_deref(), Some("low"));
        choice.model = Some("--flag".into());
        assert!(resolve(&choice).is_err());
    }
    #[test]
    fn claude_only_offers_reported_levels() {
        let lines = br#"{"type":"control_response","response":{"request_id":"tide","response":{"models":[{"value":"a","supportedEffortLevels":["low","high"]},{"value":"b"}]}}}"#;
        let cat = query(Agent::Claude, String::new(), Vec::new(), &lines[..]).unwrap();
        assert_eq!(cat.models[0].efforts, ["low", "high"]);
        assert!(cat.models[1].efforts.is_empty());
    }
}
