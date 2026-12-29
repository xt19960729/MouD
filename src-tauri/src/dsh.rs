//! DSH's ACP profile provides resumable sessions and JSON-RPC streaming.
#[cfg(test)]
#[path = "dsh_tests.rs"]
mod tests;
use crate::{
    agents::{Access, Tool, Turn},
    catalog::Selection,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::Child,
    sync::mpsc,
    thread,
    time::Duration,
};

pub struct ProbeOptions {
    pub options: Value,
    pub model_reasoning: HashMap<String, crate::catalog::DshReasoning>,
}

// Build a minimal ACP overlay, not a clone of the desktop profile. Never
// transfer the desktop credential store, account pools, hooks or CLI bridges.
pub(crate) fn profile_entries(source: &[Value], workbuddy: bool) -> Vec<Value> {
    fn fields(value: &Value, names: &[&str]) -> Value {
        let mut out = json!({});
        for &key in names {
            if let Some(v) = value.get(key) {
                out[key] = v.clone();
            }
        }
        out
    }
    let mut entries = Vec::new();
    for item in source {
        if item["disabled"] == true || item["enabled"] == false {
            continue;
        }
        let config = &item["config"];
        match item["id"].as_str() {
            Some("dsh-connect-workbuddy") if workbuddy => {
                let mut regions = json!({});
                for region in ["cn", "global"] {
                    let r = &config["regions"][region];
                    let mut settings = fields(
                        r,
                        &[
                            "enabledModelIds",
                            "imageModelIds",
                            "offModelIds",
                            "defaultThinkingEfforts",
                            "contextBudgets",
                        ],
                    );
                    settings["enabled"] = json!(r["enabled"] == true);
                    settings["showNewModelsInMainUi"] = json!(false);
                    settings["autoRefreshMultipliers"] = json!(false);
                    settings["pool"] = json!({"enabled":false,"autoCheckin":false});
                    if let Some(rows) = r["lastCatalog"].as_array() {
                        settings["lastCatalog"] = Value::Array(
                            rows.iter()
                                .map(|row| {
                                    fields(row, &["id", "name", "contextWindow", "maxTokens"])
                                })
                                .collect(),
                        );
                    }
                    regions[region] = settings;
                }
                entries.push(json!({"id":"dsh-connect-workbuddy","name":"dsh-connect-workbuddy/acp","config":{"regions":regions}}));
            }
            Some("llm-pi-ai") => {
                let mut providers = json!({});
                for (key, p) in config["providers"].as_object().into_iter().flatten() {
                    if p["enabled"] == false || !crate::catalog::valid_id(key) {
                        continue;
                    }
                    let Some(url) = p["baseURL"]
                        .as_str()
                        .and_then(|s| tauri::Url::parse(s).ok())
                    else {
                        continue;
                    };
                    if !url.username().is_empty()
                        || url.password().is_some()
                        || url.query().is_some()
                        || url.fragment().is_some()
                        || !(url.scheme() == "https"
                            || url.scheme() == "http"
                                && matches!(
                                    url.host_str(),
                                    Some("localhost" | "127.0.0.1" | "[::1]")
                                ))
                    {
                        continue;
                    }
                    let mut provider = fields(p, &["displayName", "api", "baseURL"]);
                    if let Some(var) = p["apiKeyEnv"]
                        .as_str()
                        .filter(|s| s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
                    {
                        provider["apiKeyEnv"] = json!(var);
                    }
                    provider["models"] = Value::Array(
                        p["models"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|row| row["hidden"] != true && row["enabled"] != false)
                            .map(|row| {
                                fields(
                                    row,
                                    &[
                                        "id",
                                        "name",
                                        "input",
                                        "reasoningEfforts",
                                        "contextWindow",
                                        "maxTokens",
                                    ],
                                )
                            })
                            .collect(),
                    );
                    providers[key] = provider;
                }
                entries.push(json!({"id":"llm-pi-ai","name":"@deepseek-ai/dsh-llm-pi-ai","config":{"providers":providers}}));
            }
            Some("agent-default-model") => {
                entries.push(
                    json!({"id":"agent-default-model","name":"@deepseek-ai/dsh-agent-default-model",
                    "config":fields(config,&["provider","model"])}),
                );
            }
            _ => {}
        }
    }
    entries
}

fn send(writer: &mut impl Write, value: &Value) -> Result<(), String> {
    writeln!(writer, "{value}").map_err(|e| format!("无法向 DSH 发送请求：{e}"))
}

// Convert known startup failures to a fixed, actionable message. Stderr may
// also contain provider URLs, tokens, stack frames and Node version banners.
fn diagnostic(line: &str) -> Option<&'static str> {
    if line.contains("EPERM") || line.contains("EACCES") || line.contains("os error 5") {
        Some("Windows 拒绝了 DSH 对配置或会话目录的访问，请检查当前数据目录是否可写。")
    } else if line.contains("ERR_MODULE_NOT_FOUND") || line.contains("MODULE_NOT_FOUND") {
        Some("DSH 运行时或插件模块缺失，请在 DSH Desktop 中检查插件并重新检测。")
    } else if line.contains("ENOSPC") {
        Some("DSH 数据目录所在磁盘空间不足。")
    } else if line.contains("YAMLParseError") || line.contains("YAMLSyntaxError") {
        Some("DSH 无法解析本机配置，请检查 Desktop 配置并重新检测。")
    } else if line.contains("has no configured model")
        || line.contains("no adapter registered")
        || line.contains("unknown model option")
    {
        if line.contains("workbuddy") {
            Some(
                "WorkBuddy 未加载所选模型。请在 DSH Desktop 检查插件登录和已启用模型，再重新检测。",
            )
        } else {
            Some("DSH 尚未加载此模型，请检查提供方登录或 API 密钥配置，再刷新模型列表。")
        }
    } else if line.contains("unknown reasoning effort") {
        Some("当前 DSH 模型不支持所选思考程度，请改为自动。")
    } else {
        None
    }
}

fn confirmed_model(configs: &Value, model: &str) -> bool {
    configs
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["id"] == "model")
        .and_then(|c| crate::catalog::dsh_model_id(&c["currentValue"]))
        .as_deref()
        == Some(model)
}

// Preview and durable ACP messages are two views of the same answer.
// Keep the committed text authoritative, including corrections and retries.
#[derive(Default)]
struct LiveText {
    confirmed: String,
    preview: String,
    attempt: Option<String>,
}

impl LiveText {
    fn frame(&mut self, params: &Value, turn: &mut Turn) -> bool {
        let Some(id) = params["attempt"].as_str() else {
            return false;
        };
        match params["kind"].as_str() {
            Some("start") => {
                self.attempt = Some(id.into());
                self.preview.clone_from(&self.confirmed);
                turn.status = "正在等待模型输出…";
            }
            _ if self.attempt.as_deref() != Some(id) => return false,
            Some("thinking") => turn.status = "正在思考…",
            Some("text") => {
                let Some(delta) = params["text"].as_str() else {
                    return false;
                };
                self.preview.push_str(delta);
                turn.status = "正在回复…";
            }
            Some("discard") => {
                self.attempt = None;
                self.preview.clear();
                turn.status = "正在等待模型输出…";
            }
            _ => return false,
        }
        self.render(turn);
        true
    }
    fn render(&self, turn: &mut Turn) {
        turn.text
            .clone_from(if self.preview.starts_with(&self.confirmed) {
                &self.preview
            } else {
                &self.confirmed
            });
    }
}

fn rpc(
    writer: &mut impl Write,
    reader: &mut impl BufRead,
    id: u64,
    method: &str,
    params: Value,
    turn: &mut Turn,
    update: &mut impl FnMut(&Turn) -> bool,
) -> Result<Value, String> {
    send(
        writer,
        &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
    )?;
    let mut live = LiveText::default();
    let mut line = String::new();
    loop {
        line.clear();
        if reader
            .read_line(&mut line)
            .map_err(|e| format!("读取 DSH ACP 输出失败：{e}"))?
            == 0
        {
            return Err("DSH ACP 提前关闭了连接。".into());
        }
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if message["method"] == "_tide/access" && matches!(method, "session/new" | "session/resume")
        {
            let params = &message["params"];
            turn.dsh_policy = params["sessionId"].as_str().and_then(|session| {
                serde_json::from_value(params["mode"].clone())
                    .ok()
                    .map(|mode| (session.to_owned(), mode))
            });
            continue;
        }
        if message["id"] == id && message.get("method").is_none() {
            if let Some(error) = message.get("error") {
                let details = error["data"]["details"].as_str().unwrap_or_default();
                if let Some(problem) =
                    diagnostic(details).or_else(|| error["message"].as_str().and_then(diagnostic))
                {
                    return Err(problem.into());
                }
                if error["message"] == "Internal error" {
                    return Err(match method {
                        "session/resume" => "DSH 无法恢复此会话，请新建对话或使用交接。",
                        "session/prompt" => "DSH 请求失败，请检查所选模型的登录状态与连接。",
                        _ => "DSH 初始化或模型切换失败，请检查插件和模型配置。",
                    }
                    .into());
                }
                return Err(error["message"]
                    .as_str()
                    .unwrap_or("DSH ACP 请求失败")
                    .to_owned());
            }
            if method == "session/prompt"
                && turn.text != live.confirmed
                && message["result"]["stopReason"] == "end_turn"
            {
                turn.text = live.confirmed;
                if !update(turn) {
                    return Err("DSH 回复已停止。".into());
                }
            }
            return Ok(message["result"].clone());
        }
        if matches!(
            message["method"].as_str(),
            Some("session/update" | "_tide/stream" | "_tide/usage")
        ) {
            let params = &message["params"];
            if method != "session/prompt" || params["sessionId"].as_str() != turn.session.as_deref()
            {
                continue;
            }
            if message["method"] == "_tide/usage" {
                turn.reported_tokens = params["total"].as_u64().filter(|n| *n > 0);
            } else if message["method"] == "_tide/stream" {
                if !live.frame(params, turn) {
                    continue;
                }
            } else if params["update"]["sessionUpdate"] == "agent_message_chunk" {
                let Some(text) = params["update"]["content"]["text"].as_str() else {
                    continue;
                };
                live.confirmed.push_str(text);
                live.render(turn);
                turn.status = "正在回复…";
            } else {
                turn.accept_dsh(&message);
            }
            if !update(turn) {
                if let Some(session) = turn.session.as_deref() {
                    let _ = send(
                        writer,
                        &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
                    );
                }
                return Err("DSH 回复已停止。".into());
            }
        } else if let Some(request_id) = message.get("id") {
            // The sandbox handles normal file writes; never approve escalation.
            let result = if message["method"] == "session/request_permission" {
                message["params"]["options"]
                    .as_array()
                    .and_then(|options| {
                        options
                            .iter()
                            .find(|option| option["kind"] == "reject_once")
                            .and_then(|option| option["optionId"].as_str())
                    })
                    .map(|option| json!({"outcome":{"outcome":"selected","optionId":option}}))
                    .unwrap_or_else(|| json!({"outcome":{"outcome":"cancelled"}}))
            } else {
                json!({"outcome":{"outcome":"cancelled"}})
            };
            let _ = send(
                writer,
                &json!({"jsonrpc":"2.0","id":request_id,"result":result}),
            );
        }
    }
}

fn initialize(
    writer: &mut impl Write,
    reader: &mut impl BufRead,
    turn: &mut Turn,
    update: &mut impl FnMut(&Turn) -> bool,
) -> Result<Value, String> {
    let initialized = rpc(
        writer,
        reader,
        1,
        "initialize",
        json!({
            "protocolVersion":1,
            "clientInfo":{"name":"tide","title":"Tide","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":{}
        }),
        turn,
        update,
    )?;
    send(
        writer,
        &json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
    )?;
    Ok(initialized)
}

pub fn probe(tool: &Tool, cwd: &Path) -> Option<ProbeOptions> {
    let mut child = tool
        .start_with(cwd, None, &Selection::default(), &[], Access::ReadOnly)
        .ok()?;
    let input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let errors = thread::spawn(move || {
        let mut sink = std::io::sink();
        let _ = std::io::copy(&mut BufReader::new(stderr), &mut sink);
    });
    let (tx, rx) = mpsc::channel();
    let cwd = cwd.to_path_buf();
    let allowed_models = tool.dsh_catalog.as_ref().map(|cat| cat.model_ids());
    thread::spawn(move || {
        let mut input = input;
        let mut output = BufReader::new(output);
        let mut turn = Turn::default();
        let mut ignore = |_: &Turn| true;
        let result = initialize(&mut input, &mut output, &mut turn, &mut ignore)
            .and_then(|_| {
                rpc(
                    &mut input,
                    &mut output,
                    2,
                    "session/new",
                    json!({"cwd":cwd,"mcpServers":[]}),
                    &mut turn,
                    &mut ignore,
                )
            })
            .ok()
            .and_then(|opened| {
                let session = opened["sessionId"].as_str()?.to_owned();
                let options = opened["configOptions"].clone();
                let mut model_reasoning = HashMap::new();
                if let Some(models) = allowed_models.as_ref() {
                    for (index, model) in models.iter().enumerate() {
                        let Some((provider, name)) = model.split_once('/') else {
                            continue;
                        };
                        let changed = rpc(
                            &mut input,
                            &mut output,
                            10 + index as u64,
                            "session/set_config_option",
                            json!({
                                "sessionId":session,
                                "configId":"model",
                                "value":json!([provider,name]).to_string()
                            }),
                            &mut turn,
                            &mut ignore,
                        )
                        .ok();
                        let Some(effective) = changed
                            .as_ref()
                            .filter(|result| confirmed_model(&result["configOptions"], model))
                            .map(|result| &result["configOptions"])
                        else {
                            continue;
                        };
                        let effort = effective.as_array().into_iter().flatten().find(|option| {
                            option["id"] == "reasoning_effort" || option["id"] == "reasoningEffort"
                        });
                        let Some(effort) = effort else {
                            continue;
                        };
                        let mut levels = Vec::new();
                        crate::catalog::collect_dsh_efforts(&effort["options"], &mut levels);
                        let default_effort = effort["currentValue"]
                            .as_str()
                            .filter(|value| levels.iter().any(|level| level.as_str() == *value))
                            .map(str::to_owned);
                        model_reasoning.insert(
                            model.clone(),
                            crate::catalog::DshReasoning {
                                efforts: levels,
                                default_effort,
                            },
                        );
                    }
                }
                let _ = rpc(
                    &mut input,
                    &mut output,
                    1000,
                    "session/close",
                    json!({"sessionId":session}),
                    &mut turn,
                    &mut ignore,
                );
                Some(ProbeOptions {
                    options,
                    model_reasoning,
                })
            });
        let _ = tx.send(result);
    });
    let result = rx.recv_timeout(Duration::from_secs(24)).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    // A runtime helper may inherit the stderr pipe. Never block the catalog on it.
    drop(errors);
    result.filter(|result| result.options.is_array())
}

pub fn run(
    mut child: Child,
    cwd: &Path,
    access: Access,
    session: Option<&str>,
    selection: &Selection,
    input: &str,
    images: &[(String, String)],
    mut update: impl FnMut(&Turn) -> bool,
) -> Result<Turn, String> {
    let stderr = child.stderr.take().ok_or("无法读取 DSH 错误输出。")?;
    let (tx, errors) = mpsc::channel();
    thread::spawn(move || {
        let mut reported = false;
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if !reported && let Some(problem) = diagnostic(&line) {
                let _ = tx.send(problem);
                reported = true;
            }
        }
    });
    let result: Result<Turn, String> = (|| {
        let mut writer = child.stdin.take().ok_or("无法连接 DSH。")?;
        let mut reader = BufReader::new(child.stdout.take().ok_or("无法读取 DSH 输出。")?);
        let mut turn = Turn::default();
        turn.status = "正在连接 DSH…";
        let initialized = initialize(&mut writer, &mut reader, &mut turn, &mut update)?;
        if !images.is_empty()
            && initialized["agentCapabilities"]["promptCapabilities"]["image"] != true
        {
            return Err("当前 DSH ACP 配置或模型不支持图片输入。".into());
        }
        let params = if let Some(id) = session {
            json!({"sessionId":id,"cwd":cwd,"mcpServers":[]})
        } else {
            json!({"cwd":cwd,"mcpServers":[]})
        };
        let method = if session.is_some() {
            "session/resume"
        } else {
            "session/new"
        };
        let opened = rpc(
            &mut writer,
            &mut reader,
            2,
            method,
            params,
            &mut turn,
            &mut update,
        )?;
        // ACP session/resume returns the active config without repeating sessionId.
        // In that case the caller's persisted session identifier remains authoritative.
        let session_id = opened["sessionId"]
            .as_str()
            .or(session)
            .ok_or("DSH 没有返回会话标识。")?
            .to_owned();
        if turn.dsh_policy.as_ref() != Some(&(session_id.clone(), access)) {
            return Err("DSH 未确认当前工作区权限，已停止发送。请检查 DSH 版本与项目目录。".into());
        }
        turn.session = Some(session_id.clone());

        let mut configs = opened["configOptions"].clone();
        if selection.model.is_some() {
            let model = selection.model.as_deref().unwrap_or_default();
            let (provider, name) = model
                .split_once('/')
                .ok_or("DSH 模型 ID 应为 provider/model。")?;
            let changed = rpc(
                &mut writer,
                &mut reader,
                3,
                "session/set_config_option",
                json!({
                    "sessionId":session_id,
                    "configId":"model",
                    "value":json!([provider,name]).to_string()
                }),
                &mut turn,
                &mut update,
            )?;
            configs = changed["configOptions"].clone();
            if !confirmed_model(&configs, model) {
                return Err("DSH 未确认所选模型，已停止发送，请刷新模型列表。".into());
            }
        }
        if let Some(value) = selection
            .effort
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            let effort_option = configs.as_array().and_then(|items| {
                items
                    .iter()
                    .find(|c| c["id"] == "reasoning_effort" || c["id"] == "reasoningEffort")
            });
            let Some(effort_option) = effort_option else {
                return Err("当前 DSH 模型没有可设置的思考程度。".into());
            };
            let mut supported = Vec::new();
            crate::catalog::collect_dsh_efforts(&effort_option["options"], &mut supported);
            if !supported.iter().any(|supported| supported == value) {
                return Err("当前 DSH 模型不支持所选思考程度，请重新选择。".into());
            }
            let config_id = effort_option["id"].as_str().unwrap_or("reasoning_effort");
            rpc(
                &mut writer,
                &mut reader,
                4,
                "session/set_config_option",
                json!({"sessionId":session_id,"configId":config_id,"value":value}),
                &mut turn,
                &mut update,
            )?;
        }
        turn.status = "正在处理任务…";
        if !update(&turn) {
            return Err("DSH 回复已停止。".into());
        }
        let mut prompt = vec![json!({"type":"text","text":input})];
        for (mime_type, data) in images {
            prompt.push(json!({"type":"image","mimeType":mime_type,"data":data}));
        }
        let result = rpc(
            &mut writer,
            &mut reader,
            5,
            "session/prompt",
            json!({"sessionId":session_id,"prompt":prompt}),
            &mut turn,
            &mut update,
        )?;
        turn.complete = result["stopReason"] == "end_turn";
        if !turn.complete {
            turn.error = Some(format!(
                "DSH 本轮未完整结束（{}）。",
                result["stopReason"].as_str().unwrap_or("未知状态")
            ));
        }
        if turn.text.trim().is_empty() && turn.complete {
            turn.complete = false;
            turn.error = Some("DSH 没有返回可显示的文字。".into());
        }
        let _ = rpc(
            &mut writer,
            &mut reader,
            6,
            "session/close",
            json!({"sessionId":session_id}),
            &mut turn,
            &mut update,
        );
        Ok(turn)
    })();
    let _ = child.kill();
    let _ = child.wait();
    match result {
        Err(error) if error.contains("提前关闭") || error.starts_with("无法向 DSH") => {
            Err(errors
                .recv_timeout(Duration::from_millis(250))
                .map(str::to_owned)
                .unwrap_or(error))
        }
        other => other,
    }
}

impl Turn {
    fn accept_dsh(&mut self, message: &Value) {
        let update = &message["params"]["update"];
        match update["sessionUpdate"].as_str().unwrap_or("") {
            "tool_call" | "tool_call_update" => {
                let id = update["toolCallId"].as_str().unwrap_or("");
                let state = match update["status"].as_str().unwrap_or("running") {
                    "completed" => "done",
                    "failed" => "failed",
                    "cancelled" => "stopped",
                    _ => "running",
                };
                self.progress.event(
                    id,
                    "tool",
                    "调用工具",
                    state,
                    update["title"]
                        .as_str()
                        .unwrap_or("DSH 工具")
                        .chars()
                        .take(80)
                        .collect(),
                );
                self.status = "正在执行 DSH 工具…";
            }
            "plan" => {
                if let Some(entries) = update["entries"].as_array() {
                    self.progress.plan = entries
                        .iter()
                        .filter_map(|entry| {
                            Some(crate::stream::PlanStep {
                                step: entry["content"].as_str()?.to_owned(),
                                status: entry["status"].as_str().unwrap_or("pending").to_owned(),
                            })
                        })
                        .collect();
                    self.status = "正在规划…";
                }
            }
            _ => {}
        }
    }
}
