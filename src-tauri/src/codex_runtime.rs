//! Codex writes session files even for a read-only conversation. In a low
//! integrity process, use an independent home for those writes. Never copy
//! auth.json, the original config, plugin trees or login state into LocalLow.
use crate::{catalog, storage};
use std::{fs, path::PathBuf, process::Command};

#[derive(Clone, Debug)]
pub struct Isolated {
    pub source: PathBuf,
    pub home: PathBuf,
}

const KEY: &str = "TIDE_CODEX_PROVIDER_KEY";

impl Isolated {
    pub fn detect() -> Option<Self> {
        if !storage::low_integrity().ok()? {
            return None;
        }
        Some(Self {
            source: catalog::codex_home()?,
            home: storage::local_low()
                .ok()?
                .join("studio.tide.desktop")
                .join("codex"),
        })
    }

    pub fn configure(&self, cmd: &mut Command) -> Result<(), String> {
        let text = fs::read_to_string(self.source.join("config.toml"))
            .map_err(|_| "Windows 限制了 Codex 目录写入，且无法读取原模型配置。")?;
        let config: toml::Table =
            toml::from_str(&text).map_err(|_| "无法解析 Codex config.toml，请检查配置格式。")?;
        let provider = config
            .get("model_provider")
            .and_then(|v| v.as_str())
            .filter(|p| {
                !p.is_empty()
                    && p.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            })
            .ok_or(
                "当前 Windows 进程不能写入 Codex 登录目录。隔离模式需要明确配置的模型提供方。",
            )?;
        let source = config
            .get("model_providers")
            .and_then(|v| v.get(provider))
            .and_then(|v| v.as_table())
            .ok_or("未找到可用于隔离会话的 Codex 提供方配置。")?;
        if source.get("requires_openai_auth").and_then(|v| v.as_bool()) == Some(true) {
            return Err("此提供方需要原 Codex 登录状态。受限模式不会复制登录文件。".into());
        }
        let url = source
            .get("base_url")
            .and_then(|v| v.as_str())
            .and_then(|v| tauri::Url::parse(v).ok())
            .filter(|v| {
                v.username().is_empty()
                    && v.password().is_none()
                    && v.query().is_none()
                    && v.fragment().is_none()
                    && (v.scheme() == "https"
                        || (v.scheme() == "http"
                            && matches!(v.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
            })
            .ok_or("受限模式需要不含凭据的 HTTPS 或本机服务地址。")?;
        let mut route = toml::Table::new();
        route.insert("name".into(), provider.into());
        route.insert("base_url".into(), url.as_str().trim_end_matches('/').into());
        route.insert("wire_api".into(), "responses".into());
        route.insert("requires_openai_auth".into(), false.into());
        if source
            .get("wire_api")
            .is_some_and(|v| v.as_str() != Some("responses"))
            || ["http_headers", "env_http_headers", "query_params", "auth"]
                .iter()
                .any(|k| source.contains_key(*k))
        {
            return Err("当前 Codex 提供方需要额外请求配置，无法安全地使用隔离会话。".into());
        }
        let credential = if let Some(key) = source
            .get("experimental_bearer_token")
            .and_then(|v| v.as_str())
        {
            Some(key.to_owned())
        } else if let Some(name) = source.get("env_key").and_then(|v| v.as_str()) {
            Some(std::env::var(name).map_err(|_| "未找到 Codex 提供方指定的密钥环境变量。")?)
        } else {
            None
        };
        // Only the explicitly selected provider should supply credentials and
        // routing in the isolated home, including the loopback test provider.
        cmd.env_remove(KEY).env_remove("OPENAI_API_KEY").env_remove("CODEX_API_KEY").env_remove("OPENAI_BASE_URL");
        if let Some(value) = credential {
            if value.is_empty() || value.chars().any(char::is_control) {
                return Err("Codex 提供方凭据无效。".into());
            }
            // Never interpolate the credential into a flag, error, or file.
            cmd.env(KEY, value);
            route.insert("env_key".into(), KEY.into());
        }
        let temp = self.home.join("tmp");
        fs::create_dir_all(&temp).map_err(|e| format!("无法建立 Codex 会话目录：{e}"))?;
        cmd.env("CODEX_HOME", &self.home)
            .env("TEMP", &temp)
            .env("TMP", &temp);
        let mut set = |key: &str, value: toml::Value| {
            cmd.arg("-c").arg(format!("{key}={value}"));
        };
        set(
            &format!("model_providers.{provider}"),
            toml::Value::Table(route),
        );
        set("model_provider", provider.into());
        set("windows.sandbox", "unelevated".into());
        set(
            "shell_environment_policy.exclude",
            toml::Value::Array(vec![KEY.into()]),
        );
        for field in ["model", "model_reasoning_effort"] {
            if let Some(value) = config
                .get(field)
                .and_then(|v| v.as_str())
                .filter(|v| catalog::valid_id(v))
            {
                set(field, value.into());
            }
        }
        if let Some(path) = config.get("model_catalog_json").and_then(|v| v.as_str()) {
            let path = self.source.join(path);
            if !path.is_file() {
                return Err("Codex 自定义模型目录文件不存在。".into());
            }
            set(
                "model_catalog_json",
                path.to_string_lossy().into_owned().into(),
            );
        }
        Ok(())
    }
}
