use crate::agents::{self, Agent, Tool};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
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

#[derive(Clone, Debug, Default, Serialize)]
pub struct ModelInfo {
    text_only: bool,
    id: String,
    name: Option<String>,
    efforts: Vec<String>,
    default_effort: Option<String>,
}

#[derive(Clone, Default)]
pub struct DshReasoning {
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Catalog {
    pub current: Option<String>,
    configured_effort: Option<String>,
    models: Vec<ModelInfo>,
    notice: Option<String>,
    #[serde(skip)]
    unavailable: bool,
    pub refreshing: bool,
}

// Only deserialize model metadata. Never forward config files, provider keys or
// model instructions to the WebView, or duplicate the user's agent home.
#[derive(Default, Deserialize)]
struct CodexConfig {
    model: Option<String>,
    model_reasoning_effort: Option<String>,
    model_catalog_json: Option<PathBuf>,
    model_provider: Option<String>,
}

pub(crate) fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|v| PathBuf::from(v).join(".codex")))
}

fn codex_local(home: &Path) -> Option<Catalog> {
    let config: CodexConfig = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(text) => toml::from_str(&text).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(_) => return None,
    };
    let mut cat = Catalog {
        current: config.model.filter(|s| valid_id(s)),
        configured_effort: config.model_reasoning_effort.filter(|s| valid_id(s)),
        ..Default::default()
    };
    // An explicit catalog supersedes the generic cache, even if it is empty.
    let custom = config.model_catalog_json.is_some();
    let file = match config.model_catalog_json {
        Some(path) => Some(home.join(path)),
        None if config
            .model_provider
            .as_deref()
            .is_none_or(|p| p == "openai") =>
        {
            Some(home.join("models_cache.json"))
        }
        None => None,
    };
    let catalog = file.and_then(|path| {
        if !path.is_file() || path.metadata().ok()?.len() > 16 * 1024 * 1024 {
            return None;
        }
        serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok()
    });
    if custom && catalog.as_ref().is_none_or(|c| !c["models"].is_array()) {
        return None;
    }
    let mut hidden_current = false;
    if let Some(rows) = catalog.as_ref().and_then(|v| v["models"].as_array()) {
        for row in rows {
            let Some(slug) = id(&row["slug"]) else {
                continue;
            };
            if row["hidden"] == true || row["visibility"].as_str().is_some_and(|s| s != "list") {
                hidden_current |= cat.current.as_ref() == Some(&slug);
                continue;
            }
            if cat.models.iter().any(|m| m.id == slug) {
                continue;
            }
            let mut efforts = vec![];
            for e in row["supported_reasoning_levels"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(level) = id(e).or_else(|| id(&e["effort"]))
                    && !efforts.contains(&level)
                {
                    efforts.push(level);
                }
            }
            cat.models.push(ModelInfo {
                name: row["display_name"]
                    .as_str()
                    .filter(|s| *s != slug)
                    .map(str::to_owned),
                default_effort: id(&row["default_reasoning_level"]).filter(|v| efforts.contains(v)),
                text_only: row["input_modalities"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty() && !v.iter().any(|item| item == "image")),
                id: slug,
                efforts,
            });
        }
    }
    if hidden_current
        || (custom
            && catalog.is_some()
            && !cat
                .models
                .iter()
                .any(|m| Some(&m.id) == cat.current.as_ref()))
    {
        cat.current = None;
    }
    cat.include_current();
    if cat.models.is_empty() && !custom {
        return None;
    }
    cat.notice = Some(
        if cat.models.is_empty() {
            "Codex 自定义目录没有可列出的模型，请检查模型配置。"
        } else {
            "Codex 运行时未返回列表，当前显示本机配置或缓存。对话连接尚未验证。"
        }
        .into(),
    );
    Some(cat)
}

pub(crate) fn valid_id(s: &str) -> bool {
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
            if agent != Agent::Dsh {
                args.extend(["--model".into(), model.clone()]);
            }
        }
        if let Some(level) = &self.effort {
            if !valid_id(level) {
                return Err("思考程度格式无效。".into());
            }
            match agent {
                Agent::Codex => {
                    args.extend(["-c".into(), format!("model_reasoning_effort=\"{level}\"")])
                }
                Agent::Dsh => {}
                Agent::Claude => args.extend(["--effort".into(), level.clone()]),
                Agent::Gemini => return Err("Gemini CLI 暂不支持单独设置思考程度。".into()),
            }
        }
        Ok(())
    }
}

impl Catalog {
    pub fn refreshed(mut self, previous: Option<&Self>) -> Self {
        if self.unavailable
            && let Some(old) = previous.filter(|old| !old.models.is_empty())
        {
            self = old.clone();
            self.notice = Some("刷新失败，暂时显示上次读取的模型，请检查智能体运行状态。".into());
        }
        self.refreshing = false;
        self
    }

    pub fn model_ids(&self) -> Vec<String> {
        self.models.iter().map(|m| m.id.clone()).collect()
    }

    pub fn desktop_dsh(entries: &[Value], workbuddy_enabled: bool) -> Self {
        let mut cat = Self::default();
        let config = |key: &str| {
            entries
                .iter()
                .find(|v| v["id"] == key && v["disabled"] != true && v["enabled"] != false)
                .map(|entry| &entry["config"])
                .unwrap_or(&Value::Null)
        };
        let mut add = |provider: &str, model: &str, name: Option<&str>, efforts: Vec<String>| {
            let route = format!("{provider}/{model}");
            if valid_id(provider)
                && valid_id(model)
                && valid_id(&route)
                && !cat.models.iter().any(|m| m.id == route)
            {
                cat.models.push(ModelInfo {
                    id: route,
                    name: name
                        .filter(|s| !s.is_empty() && *s != model)
                        .map(str::to_owned),
                    efforts,
                    ..Default::default()
                });
            }
        };
        if workbuddy_enabled
            && let Some(regions) = config("dsh-connect-workbuddy")["regions"].as_object()
        {
            for (region_key, region) in regions.iter().filter(|(_, v)| v["enabled"] == true) {
                for item in region["enabledModelIds"].as_array().into_iter().flatten() {
                    let Some(model) = item.as_str() else { continue };
                    if region["offModelIds"]
                        .as_array()
                        .is_some_and(|off| off.contains(item))
                    {
                        continue;
                    }
                    let name = region["lastCatalog"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|m| m["id"] == *item)
                        .and_then(|m| m["name"].as_str());
                    let provider = if region_key == "global" {
                        "workbuddy-global"
                    } else {
                        "workbuddy"
                    };
                    add(provider, model, name, vec![]);
                }
            }
        }
        if let Some(providers) = config("llm-pi-ai")["providers"].as_object() {
            for (provider, provider_config) in providers {
                if provider_config["enabled"] == false {
                    continue;
                }
                for row in provider_config["models"].as_array().into_iter().flatten() {
                    let Some(model) = row["id"].as_str() else {
                        continue;
                    };
                    if row["enabled"] == false || row["hidden"] == true {
                        continue;
                    }
                    let mut efforts: Vec<_> = row["reasoningEfforts"]
                        .as_object()
                        .into_iter()
                        .flat_map(|v| v.iter())
                        .filter(|(key, value)| {
                            valid_id(key)
                                && key.as_str() != "auto"
                                && **value != false
                                && !value.is_null()
                        })
                        .map(|(key, _)| key.clone())
                        .collect();
                    efforts.sort_by_key(|level| {
                        [
                            "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
                        ]
                        .iter()
                        .position(|v| *v == level)
                        .unwrap_or(usize::MAX)
                    });
                    add(provider, model, row["name"].as_str(), efforts);
                }
            }
        }
        let default = config("agent-default-model");
        if let (Some(provider), Some(model)) = (id(&default["provider"]), id(&default["model"])) {
            let route = format!("{provider}/{model}");
            cat.current = cat.models.iter().any(|m| m.id == route).then_some(route);
        }
        cat
    }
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
        if let Some(level) = choice
            .effort
            .as_deref()
            .filter(|level| !(agent == Agent::Dsh && level.is_empty()))
        {
            if !info.is_some_and(|m| m.efforts.iter().any(|supported| supported == level)) {
                return Err("当前模型未提供此思考程度，请改为默认或刷新模型列表。".into());
            }
        }
        // A resumed Codex thread can otherwise inherit the previous turn's overrides.
        if agent == Agent::Codex || agent == Agent::Dsh {
            resolved.model = model.cloned();
            if let Some(info) = info {
                let configured = self
                    .configured_effort
                    .as_ref()
                    .filter(|v| info.efforts.contains(v));
                if resolved.effort.is_none() {
                    // DSH applies its configured reasoning level when the model changes.
                    // Sending a guessed or empty effort can make WorkBuddy reject the turn.
                    if agent != Agent::Dsh {
                        resolved.effort = if choice.model.is_none() {
                            configured.cloned()
                        } else {
                            None
                        }
                        .or_else(|| info.default_effort.clone());
                    }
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
                name: row["name"].as_str().map(str::to_owned),
                efforts,
                default_effort,
            });
        }
    }

    pub fn load(tool: &Tool, cwd: &Path) -> Self {
        if tool.id == Agent::Dsh {
            let local = tool.dsh_catalog.as_ref();
            // A failed Desktop profile sync must not expose the default ACP
            // provider list, nor drop configured routes (such as WorkBuddy).
            if let Some(notice) = &tool.startup_notice {
                let mut catalog = local.cloned().unwrap_or_default();
                catalog.unavailable = local.is_none();
                catalog.notice = Some(notice.clone());
                return catalog;
            }
            if let Some(probed) = crate::dsh::probe(tool, cwd) {
                let mut catalog = Self::default();
                catalog.add_dsh_options(
                    &probed.options,
                    &probed.model_reasoning,
                    local.map(Self::model_ids).as_deref(),
                );
                let mut unconfirmed = 0;
                if let Some(local) = local {
                    // Some ACP providers register only when a user actually selects
                    // one of their models. Keep the Desktop allow-list during probes.
                    for model in &local.models {
                        if !catalog.models.iter().any(|live| live.id == model.id) {
                            unconfirmed += 1;
                            catalog.models.push(model.clone());
                        }
                    }
                    if !catalog
                        .models
                        .iter()
                        .any(|m| Some(&m.id) == catalog.current.as_ref())
                    {
                        catalog.current = local.current.clone();
                    }
                } else {
                    catalog.include_current();
                }
                if !catalog.models.is_empty() {
                    if !catalog
                        .models
                        .iter()
                        .any(|m| Some(&m.id) == catalog.current.as_ref())
                    {
                        catalog.current = None;
                    }
                    catalog.notice = Some(if unconfirmed > 0 {
                        format!(
                            "有 {unconfirmed} 个模型仅在 Desktop 配置中找到，尚未由 DSH 确认。请检查插件和提供方登录。"
                        )
                    } else if local.is_some() {
                        "仅显示 DSH 当前启用和插件已配置的模型。".into()
                    } else {
                        "模型与思考档位读取自 DSH ACP 配置。".into()
                    });
                    return catalog;
                }
            }
            let mut catalog = local.cloned().unwrap_or_default();
            catalog.unavailable = local.is_none();
            catalog.notice = Some(if local.is_none() {
                "未读到 DSH ACP 配置，请检查 DSH 安装和登录状态。".into()
            } else if catalog.models.is_empty() {
                "DSH Desktop 未配置可用模型，请先在桌面端启用。".into()
            } else {
                "ACP 未返回可用列表，当前显示 DSH Desktop 已启用的模型。对话连接尚未验证。".into()
            });
            return catalog;
        }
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
        probe(tool, cwd)
            .or_else(|| {
                if tool.id == Agent::Codex {
                    codex_home().and_then(|home| codex_local(&home))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| Self {
                unavailable: true,
                notice: Some("未读到模型列表，可刷新、使用默认设置或手动输入 ID。".into()),
                ..Default::default()
            })
    }

    fn add_dsh_options(
        &mut self,
        options: &Value,
        model_reasoning: &std::collections::HashMap<String, DshReasoning>,
        allowed: Option<&[String]>,
    ) {
        let rows = options.as_array().into_iter().flatten();
        let mut models = vec![];
        for option in rows {
            if option["id"] != "model" {
                continue;
            }
            self.current = dsh_model_id(&option["currentValue"]);
            collect_dsh_models(&option["options"], &mut models);
        }
        let effort = options
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["id"] == "reasoning_effort" || o["id"] == "reasoningEffort");
        let mut efforts = vec![];
        if let Some(option) = effort {
            self.configured_effort =
                id(&option["currentValue"]).filter(|v| !v.eq_ignore_ascii_case("auto"));
            collect_dsh_efforts(&option["options"], &mut efforts);
        }
        for (model, name) in models {
            if allowed.is_some_and(|allowlist| !allowlist.contains(&model)) {
                continue;
            }
            if self.models.iter().any(|old| old.id == model) {
                continue;
            }
            let is_current = self.current.as_deref() == Some(model.as_str());
            let reasoning = model_reasoning.get(&model);
            self.models.push(ModelInfo {
                id: model,
                name,
                efforts: reasoning.map_or_else(
                    || if is_current { efforts.clone() } else { vec![] },
                    |reasoning| reasoning.efforts.clone(),
                ),
                default_effort: reasoning
                    .and_then(|reasoning| reasoning.default_effort.clone())
                    .or_else(|| {
                        if is_current {
                            self.configured_effort.clone()
                        } else {
                            None
                        }
                    }),
                ..Default::default()
            });
        }
    }
}

pub(crate) fn dsh_model_id(value: &Value) -> Option<String> {
    if let Some(parts) = value.as_array() {
        let provider = parts.first()?.as_str()?;
        let model = parts.get(1)?.as_str()?;
        if valid_id(provider) && valid_id(model) {
            return Some(format!("{provider}/{model}"));
        }
        return None;
    }
    let raw = value.as_str()?;
    if let Ok(parsed) = serde_json::from_str::<Value>(raw)
        && let Some(route) = dsh_model_id(&parsed)
    {
        return Some(route);
    }
    valid_id(raw).then(|| raw.to_owned())
}

fn collect_dsh_models(value: &Value, out: &mut Vec<(String, Option<String>)>) {
    for item in value.as_array().into_iter().flatten() {
        if let Some(model) = dsh_model_id(&item["value"])
            && !out.iter().any(|(existing, _)| existing == &model)
        {
            out.push((model, item["name"].as_str().map(str::to_owned)));
        }
        collect_dsh_models(&item["options"], out);
    }
}

pub(crate) fn collect_dsh_efforts(value: &Value, out: &mut Vec<String>) {
    for item in value.as_array().into_iter().flatten() {
        if let Some(v) = id(&item["value"])
            && !v.eq_ignore_ascii_case("auto")
            && !v.is_empty()
            && !out.contains(&v)
        {
            out.push(v);
        }
        collect_dsh_efforts(&item["options"], out);
    }
}

// Discovery uses only CLI metadata; never forward the raw config or subprocess logs to the UI.
fn probe(tool: &Tool, cwd: &Path) -> Option<Catalog> {
    let agent = tool.id;
    let mut cmd = tool.command(cwd).ok()?;
    match agent {
        Agent::Dsh => return None,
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
        if !lines.find(|v| v["id"] == 1)?["result"].is_object() {
            return None;
        }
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
            if !reply["result"]["data"].is_array() {
                return None;
            }
            cat.add_models(agent, &reply["result"]["data"]);
            cursor = reply["result"]["nextCursor"].clone();
            if !cursor.is_string() {
                break;
            }
        }
    }
    if cat.models.is_empty() {
        return None;
    }
    cat.include_current();
    Some(cat)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Uses installed local agents for metadata only, no chat prompts"]
    fn local_model_discovery() {
        let cwd = std::env::current_dir().unwrap();
        for tool in agents::discover()
            .into_iter()
            .filter(|t| matches!(t.id, Agent::Dsh | Agent::Codex) && t.path.is_some())
        {
            let catalog = Catalog::load(&tool, &cwd);
            eprintln!(
                "{:?} default={:?}, models={:?}, notice={:?}",
                tool.id,
                catalog.current,
                catalog
                    .models
                    .iter()
                    .map(|m| (&m.id, &m.efforts))
                    .collect::<Vec<_>>(),
                catalog.notice
            );
            assert!(!catalog.models.is_empty());
            for id in catalog.model_ids() {
                assert!(
                    catalog
                        .resolve(
                            tool.id,
                            &Selection {
                                model: Some(id),
                                effort: None
                            }
                        )
                        .is_ok()
                );
            }
        }
    }

    #[test]
    fn codex_uses_explicit_catalog_not_stale_cache() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("config.toml"),"model = 'local'\nmodel_provider = 'custom'\nmodel_reasoning_effort = 'high'\nmodel_catalog_json = 'custom.json'\napi_key = 'not-for-ui'\n").unwrap();
        std::fs::write(
            root.join("models_cache.json"),
            r#"{"models":[{"slug":"unwanted"}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("custom.json"),r#"{"models":[
            {"slug":"local","visibility":"list","input_modalities":["text"],"default_reasoning_level":"low",
             "supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}],"base_instructions":"not-for-ui"},
            {"slug":"other","visibility":"hide"},{"slug":"secret","hidden":true},{"slug":"local"}
        ]}"#).unwrap();
        let cat = codex_local(&root).unwrap();
        assert_eq!(cat.model_ids(), ["local"]);
        assert!(cat.text_only(&Selection::default()));
        assert_eq!(
            cat.resolve(Agent::Codex, &Selection::default())
                .unwrap()
                .effort
                .as_deref(),
            Some("high")
        );
        assert!(!serde_json::to_string(&cat).unwrap().contains("not-for-ui"));
        std::fs::write(root.join("custom.json"), r#"{"models":[]}"#).unwrap();
        assert!(codex_local(&root).unwrap().models.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn desktop_models_are_allowlisted_and_failed_refresh_does_not_erase_them() {
        let settings = [
            json!({"id":"agent-default-model","config":{"provider":"workbuddy","model":"enabled"}}),
            json!({"id":"dsh-connect-workbuddy","config":{"regions":{
                "cn":{"enabled":true,"enabledModelIds":["enabled","off"],"offModelIds":["off"],"lastCatalog":[{"id":"hidden"}]},
                "global":{"enabled":false,"enabledModelIds":["not-for-ui"]}}}}),
            json!({"id":"llm-pi-ai","config":{"providers":{"mine":{"models":[{"id":"a","reasoningEfforts":{"high":"high","max":false}},{"id":"b","hidden":true}]},"other":{"enabled":false,"models":[{"id":"b"}]}}}}),
        ];
        let old = Catalog::desktop_dsh(&settings, true);
        assert_eq!(old.model_ids(), ["workbuddy/enabled", "mine/a"]);
        assert_eq!(old.current.as_deref(), Some("workbuddy/enabled"));
        assert_eq!(old.models[1].efforts, ["high"]);
        assert!(old.models[0].efforts.is_empty());
        let newer = Catalog::desktop_dsh(&settings, false).refreshed(Some(&old));
        assert_eq!(newer.model_ids(), ["mine/a"]);
        assert!(newer.current.is_none());
        let failed = Catalog {
            unavailable: true,
            ..Default::default()
        }
        .refreshed(Some(&old));
        assert_eq!(failed.model_ids(), old.model_ids());
        assert!(!failed.refreshing);
        assert!(Catalog::default().refreshed(Some(&old)).models.is_empty());
    }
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
