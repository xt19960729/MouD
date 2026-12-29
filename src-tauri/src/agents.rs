use crate::catalog::Selection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Codex,
    Dsh,
    Claude,
    Gemini,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Access {
    #[default]
    ReadOnly,
    WorkspaceWrite,
}
impl Access {
    pub fn mode(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Chat,
    Cli,
}

#[derive(Serialize, Clone)]
pub struct Tool {
    pub id: Agent,
    pub path: Option<PathBuf>,
    pub cli: Option<PathBuf>,
    pub chat: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) codex_runtime: Option<crate::codex_runtime::Isolated>,
    #[serde(skip)]
    node: Option<PathBuf>,
    #[serde(skip)]
    desktop_entry: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) dsh_profile: Option<String>,
    #[serde(skip)]
    pub(crate) dsh_runtime_home: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) dsh_catalog: Option<crate::catalog::Catalog>,
    #[serde(skip)]
    pub(crate) startup_notice: Option<String>,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn registry_string(key: HKEY, name: &str) -> Option<String> {
    let name = wide(name);
    let mut buffer = vec![0u16; 2048];
    let mut size = (buffer.len() * std::mem::size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            key,
            null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != 0 {
        return None;
    }
    let length = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]))
}

fn installed_dsh_desktops() -> Vec<PathBuf> {
    let uninstall_roots = [
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    let mut installs = Vec::new();
    for (root, path) in uninstall_roots {
        let path = wide(path);
        let mut uninstall = null_mut();
        if unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut uninstall) } != 0 {
            continue;
        }
        let mut index = 0;
        loop {
            let mut name = [0u16; 512];
            let mut length = name.len() as u32;
            if unsafe {
                RegEnumKeyExW(
                    uninstall,
                    index,
                    name.as_mut_ptr(),
                    &mut length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            } != 0
            {
                break;
            }
            index += 1;
            let subkey = wide(&String::from_utf16_lossy(&name[..length as usize]));
            let mut app = null_mut();
            if unsafe { RegOpenKeyExW(uninstall, subkey.as_ptr(), 0, KEY_READ, &mut app) } != 0 {
                continue;
            }
            let display = registry_string(app, "DisplayName").unwrap_or_default();
            if display.to_ascii_lowercase().contains("deepseek harness") {
                if let Some(location) = registry_string(app, "InstallLocation") {
                    installs.push(PathBuf::from(location));
                }
            }
            unsafe { RegCloseKey(app) };
        }
        unsafe { RegCloseKey(uninstall) };
    }
    installs
}

fn dsh_home() -> Option<PathBuf> {
    env::var_os("DSH_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".dsh")))
}

// Let the installed plugin open its own sign-in read-only, via its documented
// desktop auth-file setting. Never deserialize tokens or choose between users.
fn single_workbuddy_login(home: &Path, region: &str) -> Option<PathBuf> {
    let dir = home.join("workbuddy-vault").join(region);
    let mut files = std::fs::read_dir(dir).ok()?.filter_map(|entry| {
        let entry = entry.ok()?;
        let path = entry.path();
        let id = path.file_stem()?.to_str()?;
        (path.extension()? == "json"
            && id.len() == 24
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && entry.file_type().ok()?.is_file())
        .then_some(path)
    });
    let only = files.next()?;
    files.next().is_none().then_some(only)
}

fn protect_workbuddy_cache(home: &Path) -> Result<(), String> {
    // The plugin normally mirrors desktop sign-ins to a plaintext vault.
    // Reserve that name as a regular file in Tide's isolated home so a
    // read-only sign-in cannot be mirrored into the lower integrity zone.
    let guard = home.join("workbuddy-vault");
    match std::fs::File::create_new(&guard) {
        Ok(_) => Ok(()),
        Err(_)
            if guard
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == 0) =>
        {
            Ok(())
        }
        Err(_) => Err("无法阻止 WorkBuddy 在备用目录缓存登录信息，已停止连接。".into()),
    }
}

fn copy_plugin_tree(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| format!("创建 Tide DSH 插件目录失败：{e}"))?;
    let entries = std::fs::read_dir(source).map_err(|e| format!("读取 WorkBuddy 插件失败：{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取 WorkBuddy 插件文件失败：{e}"))?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|e| format!("读取 WorkBuddy 插件文件类型失败：{e}"))?;
        if kind.is_dir() {
            if entry.file_name() == "node_modules" {
                continue;
            }
            copy_plugin_tree(&from, &to)?;
        } else if kind.is_file() {
            std::fs::copy(&from, &to).map_err(|e| format!("复制 WorkBuddy 插件失败：{e}"))?;
        }
    }
    Ok(())
}

fn profile_entry(entries: &[Value], id: &str) -> Option<Value> {
    entries.iter().find(|entry| entry["id"] == id).cloned()
}

// Reuse a matching profile even when Windows only permits reading the DSH directory.
fn sync_profile_file(path: PathBuf, content: impl AsRef<[u8]>) -> std::io::Result<()> {
    let content = content.as_ref();
    if std::fs::read(&path).is_ok_and(|previous| previous == content) {
        return Ok(());
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, content)
        .and_then(|_| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

// This extra layer applies only to Tide's child process, including CLI-only
// installations. Do not modify the user's ACP or TUI plugin configuration.
fn stream_patch(home: &Path) -> Result<PathBuf, String> {
    let dir = home.join("tide-stream-v2");
    let file = dir.join("live.mjs");
    let url = tauri::Url::from_file_path(&file).map_err(|_| "DSH 目录必须为绝对路径。")?;
    let patch = dir.join("live.patch.yml");
    let layer = serde_json::json!([{"insert":[{"id":"tide-live-text","name":url.as_str()}]}]);
    std::fs::create_dir_all(&dir)
        .and_then(|_| sync_profile_file(file, include_bytes!("dsh_stream.mjs")))
        .and_then(|_| sync_profile_file(patch.clone(), layer.to_string()))
        .map_err(|e| format!("无法准备 DSH 流式输出插件：{e}"))?;
    Ok(patch)
}

fn desktop_settings(
    home: &Path,
    runtime_home: Option<&Path>,
) -> Result<(Option<String>, crate::catalog::Catalog, Option<String>), String> {
    let desktop = home.join("profiles/desktop");
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(desktop.join("package.json")).map_err(|_| "无法读取 DSH Desktop 配置。")?,
    )
    .map_err(|_| "DSH Desktop 配置格式错误。")?;
    let patch = std::fs::read_to_string(desktop.join("cordis.patch.yml"))
        .map_err(|_| "无法读取 DSH Desktop 插件设置。")?;
    let entries: Vec<Value> =
        yaml_serde::from_str(&patch).map_err(|_| "DSH Desktop 插件配置格式错误。")?;
    let enabled = manifest["dsh"]["profile"]["bundles"]
        .as_array()
        .is_some_and(|bundles| bundles.iter().any(|v| v == "dsh-connect-workbuddy"))
        && entries.iter().any(|v| {
            v["id"] == "dsh-connect-workbuddy" && v["disabled"] != true && v["enabled"] != false
        });
    let catalog = crate::catalog::Catalog::desktop_dsh(&entries, enabled);
    if !enabled && runtime_home.is_none() {
        return Ok((None, catalog, None));
    }
    let target = runtime_home.unwrap_or(home);
    let entries = if runtime_home.is_some() {
        crate::dsh::profile_entries(&entries, enabled)
    } else {
        entries
    };
    match prepare_dsh_acp_profile(home, target, manifest, &entries, &catalog.model_ids(), enabled) {
        Ok(()) => Ok((Some("tide-acp".into()), catalog, None)),
        Err(e) if runtime_home.is_some() => Ok((None, catalog, Some(e))),
        Err(_) => Ok((
            None,
            catalog,
            Some(
                "WorkBuddy 配置同步失败。显示 DSH Desktop 已启用的模型，插件对话和思考档位可能不可用。".into(),
            ),
        )),
    }
}

pub(crate) fn prepare_dsh_acp_profile(
    home: &Path,
    target: &Path,
    manifest: Value,
    source_entries: &[Value],
    allowed_models: &[String],
    workbuddy_enabled: bool,
) -> Result<(), String> {
    let workbuddy_source = profile_entry(source_entries, "dsh-connect-workbuddy");
    let pi_ai = profile_entry(source_entries, "llm-pi-ai");
    let default_model = profile_entry(source_entries, "agent-default-model");
    let mut entries = Vec::new();
    if let Some(mut workbuddy) = workbuddy_source {
        workbuddy["name"] = Value::String("dsh-connect-workbuddy/acp".into());
        // A patch cannot replace an existing bundle entry's name. Insert
        // the ACP export directly instead of loading the Desktop export.
        entries.push(serde_json::json!({"insert":[workbuddy]}));
    }
    if let Some(pi_ai) = pi_ai {
        if home != target
            && pi_ai["config"]["providers"]
                .as_object()
                .is_some_and(|p| !p.is_empty())
        {
            // Let DSH's own credentials provider resolve configured references.
            // Do not feed it a legacy flat document: it would try to migrate it.
            use std::io::{BufRead, BufReader, Read};
            let path = home.join(".credentials.yaml");
            if let Ok(file) = std::fs::File::open(&path)
                && BufReader::new(file.take(4096))
                    .lines()
                    .map_while(Result::ok)
                    .any(|line| line.trim_end() == "version: 1")
            {
                entries.push(serde_json::json!({
                    "id":"credentials","config":{"path":path,"watch":false}
                }));
            }
        }
        entries.push(pi_ai);
    }
    // The bundled DeepSeek providers otherwise probe their own remote
    // catalog even for a profile using only custom providers and WorkBuddy.
    if !allowed_models.is_empty() && !allowed_models.iter().any(|id| id.starts_with("deepseek-")) {
        for id in ["llm-deepseek", "llm-deepseek-account"] {
            entries.push(serde_json::json!({"id":id, "disabled":true}));
        }
    }
    if let Some(model) = default_model {
        let provider = model["config"]["provider"].as_str().map(str::to_owned);
        let name = model["config"]["model"].as_str().map(str::to_owned);
        let acp_route = if let (Some(provider), Some(name)) = (provider, name) {
            let route = format!("{provider}/{name}");
            allowed_models.contains(&route).then_some((provider, name))
        } else {
            None
        };
        entries.push(model);
        if let Some((provider, name)) = acp_route {
            entries.push(serde_json::json!({
                "id": "acp",
                "config": {"provider": provider, "model": name}
            }));
        }
    }

    let profile_dir = target.join("profiles/tide-acp");
    let mut tide_manifest = serde_json::json!({
        "name":"dsh-profile-tide-acp", "private":true, "dependencies":{},
        "dsh":{"profile":{"bundles":["@deepseek-ai/dsh-base","@deepseek-ai/dsh-acp-app"]}}
    });
    if workbuddy_enabled {
        let plugin_source = home.join("profiles/desktop/node_modules/dsh-connect-workbuddy");
        let plugin_manifest: Value = serde_json::from_slice(
            &std::fs::read(plugin_source.join("package.json"))
                .map_err(|_| "找不到 DSH Desktop 已安装的 WorkBuddy 插件。")?,
        )
        .map_err(|_| "解析 WorkBuddy 插件清单失败。")?;
        if plugin_manifest["exports"]["./acp"].is_null() {
            return Err("当前 WorkBuddy 插件版本没有提供 ACP 入口。".into());
        }
        let plugin_target = profile_dir.join("node_modules/dsh-connect-workbuddy");
        let source_version = plugin_manifest["version"]
            .as_str()
            .ok_or("WorkBuddy 缺少版本号。")?;
        let target_version = std::fs::read(plugin_target.join("package.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|manifest| manifest["version"].as_str().map(str::to_owned));
        if Some(source_version) != target_version.as_deref()
            || !plugin_target.join("lib/acp.js").is_file()
        {
            if plugin_target.exists() {
                std::fs::remove_dir_all(&plugin_target)
                    .map_err(|e| format!("更新 Tide WorkBuddy 插件副本失败：{e}"))?;
            }
            copy_plugin_tree(&plugin_source, &plugin_target)?;
        }

        let dependency = manifest["dependencies"]["dsh-connect-workbuddy"]
            .as_str()
            .unwrap_or(source_version);
        tide_manifest["dependencies"] = serde_json::json!({"dsh-connect-workbuddy": dependency});
    }
    std::fs::create_dir_all(&profile_dir)
        .map_err(|e| format!("创建 Tide DSH profile 失败：{e}"))?;
    sync_profile_file(
        profile_dir.join("package.json"),
        serde_json::to_vec_pretty(&tide_manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("保存 Tide DSH profile 失败：{e}"))?;
    let patch =
        yaml_serde::to_string(&entries).map_err(|e| format!("写入 Tide DSH 配置失败：{e}"))?;
    sync_profile_file(profile_dir.join("cordis.patch.yml"), patch)
        .map_err(|e| format!("保存 Tide WorkBuddy 设置失败：{e}"))?;
    if !profile_dir.join("cordis.yml").is_file() {
        sync_profile_file(profile_dir.join("cordis.yml"), "[]\n")
            .map_err(|e| format!("初始化 Tide DSH profile 失败：{e}"))?;
    }
    sync_profile_file(
        profile_dir.join("pnpm-workspace.yaml"),
        "packages:\n  - .\n",
    )
    .map_err(|e| format!("初始化 Tide DSH profile 失败：{e}"))?;
    Ok(())
}

fn dsh_desktop_runtime() -> Option<(PathBuf, PathBuf)> {
    for install in installed_dsh_desktops() {
        let exe = install.join("DeepSeek Harness.exe");
        let resources = install.join("resources");
        let asar = resources.join("app.asar");
        let shim = resources.join("runtime/cli/bin/dsh.cmd");
        let Ok(shim_source) = std::fs::read_to_string(&shim) else {
            continue;
        };
        let cli = asar.join("dsh/node_modules/@deepseek-ai/dsh-desktop-host/lib/cli.js");
        if exe.is_file() && asar.is_file() && shim_source.contains("dsh-desktop-host\\lib\\cli.js")
        {
            return Some((exe, cli));
        }
    }
    None
}

// Explorer does not normally inherit the PATH that Codex Desktop gives its
// children. Ask Windows for the current user's package, not a versioned path.
fn codex_store_runtime() -> Option<PathBuf> {
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER,
        Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
    };
    let family = wide("OpenAI.Codex_2p2nqsd0c76g0");
    let (mut count, mut len) = (0, 0);
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut len,
            null_mut(),
        )
    } != ERROR_INSUFFICIENT_BUFFER
    {
        return None;
    }
    let mut names = vec![null_mut(); count as usize];
    let mut buffer = vec![0u16; len as usize];
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut len,
            buffer.as_mut_ptr(),
        )
    } != 0
    {
        return None;
    }
    // The name pointers are owned by buffer until the end of this function.
    for name in names.into_iter().take(count as usize) {
        let mut path = vec![0u16; 32768];
        let mut size = path.len() as u32;
        if unsafe { GetPackagePathByFullName(name, &mut size, path.as_mut_ptr()) } == 0 {
            let end = path.iter().position(|v| *v == 0)?;
            let exe = PathBuf::from(String::from_utf16_lossy(&path[..end]))
                .join("app/resources/codex.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

// A Desktop install may put either the GUI folder or its resources on
// PATH. Neither the GUI itself nor its embedded binary is a standalone CLI.
fn codex_bundle(dir: &Path) -> Option<PathBuf> {
    let app = if dir
        .file_name()
        .is_some_and(|v| v.eq_ignore_ascii_case("resources"))
    {
        dir.parent()?
    } else {
        dir
    };
    let runtime = app.join("resources/codex.exe");
    (app.join("Codex.exe").is_file() && runtime.is_file()).then_some(runtime)
}

fn npm_bin(dir: &Path, package: &str, command: &str) -> Option<PathBuf> {
    let root = dir.join("node_modules").join(package);
    let metadata = std::fs::read(root.join("package.json")).ok()?;
    let metadata: Value = serde_json::from_slice(&metadata).ok()?;
    let entry = metadata["bin"]
        .as_str()
        .or_else(|| metadata["bin"][command].as_str())
        .or_else(|| {
            metadata["bin"]
                .as_object()?
                .values()
                .find_map(Value::as_str)
        })?;
    let path = root.join(entry);
    path.is_file().then_some(path)
}

pub fn discover() -> Vec<Tool> {
    let dsh_runtime_home = crate::storage::low_integrity()
        .ok()
        .filter(|v| *v)
        .and_then(|_| crate::storage::local_low().ok())
        .map(|root| root.join("studio.tide.desktop").join("dsh"));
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
    let dsh_node = env::var_os("TIDE_DSH_NODE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .or_else(|| {
            env::var_os("LOCALAPPDATA")
                .map(|dir| {
                    PathBuf::from(dir)
                        .join("studio.tide.desktop/dsh-node/node_modules/node-win-x64/bin/node.exe")
                })
                .filter(|p| p.is_file())
        })
        .or_else(|| node.clone());
    let codex_chat = codex_store_runtime()
        .or_else(|| dirs.iter().find_map(|d| codex_bundle(d)))
        .or_else(|| {
            codex_bundle(&PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Programs/Codex"))
        });
    let dsh_chat = dsh_desktop_runtime();
    [
        (Agent::Codex, "codex.exe", "@openai/codex/bin/codex.js"),
        (Agent::Dsh, "dsh.exe", ""),
        (
            Agent::Claude,
            "claude.exe",
            "@anthropic-ai/claude-code/cli.js",
        ),
        (
            Agent::Gemini,
            "gemini.exe",
            "@google/gemini-cli/dist/index.js",
        ),
    ]
    .into_iter()
    .map(|(id, exe, js)| {
        let node = if id == Agent::Dsh {
            dsh_node.clone()
        } else {
            node.clone()
        };
        let cli = dirs.iter().find_map(|dir| {
            let file = dir.join(exe);
            if file.is_file()
                && !(id == Agent::Codex
                    && (codex_bundle(dir).is_some()
                        || codex_chat
                            .as_ref()
                            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(file.as_os_str()))))
            {
                return Some(file);
            }
            if id == Agent::Codex {
                let vendor = dir
                    .join("node_modules/@openai/codex/node_modules")
                    .join("@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc");
                for binary in ["bin/codex.exe", "codex/codex.exe"] {
                    if vendor.join(binary).is_file() {
                        return Some(vendor.join(binary));
                    }
                }
            }
            let entry = if id == Agent::Dsh {
                npm_bin(dir, "@deepseek-ai/dsh", "dsh")?
            } else {
                dir.join("node_modules").join(js)
            };
            (node.is_some() && entry.is_file()).then_some(entry)
        });
        let mut tool = Tool {
            id,
            cli,
            chat: match id {
                Agent::Codex => codex_chat.clone(),
                Agent::Dsh => dsh_chat.as_ref().map(|(exe, _)| exe.clone()),
                _ => None,
            },
            path: None,
            node,
            desktop_entry: None,
            codex_runtime: if id == Agent::Codex {
                crate::codex_runtime::Isolated::detect()
            } else {
                None
            },
            dsh_profile: None,
            dsh_runtime_home: None,
            dsh_catalog: None,
            startup_notice: None,
        };
        tool.select_mode(Mode::Auto);
        if id == Agent::Dsh {
            tool.dsh_runtime_home = dsh_runtime_home.clone();
            // Runtime and settings are independent: the npm CLI can use the
            // Desktop model allow-list, WorkBuddy and existing ACP sessions.
            tool.desktop_entry = dsh_chat.as_ref().map(|(_, entry)| entry.clone());
            if tool.path.is_some()
                && let Some(home) = dsh_home()
                && home.join("profiles/desktop/cordis.patch.yml").is_file()
            {
                match desktop_settings(&home, dsh_runtime_home.as_deref()) {
                    Ok((profile, catalog, notice)) => {
                        tool.dsh_profile = profile;
                        tool.dsh_catalog = Some(catalog);
                        tool.startup_notice = notice;
                    }
                    Err(error) => tool.startup_notice = Some(error),
                }
            }
        }
        tool
    })
    .collect()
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
        Agent::Dsh => vec!["--profile", "acp"],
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
    if let Some(id) = session.filter(|_| agent != Agent::Dsh) {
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
    pub fn resolve_mode(&self, mode: Mode) -> Option<&PathBuf> {
        match mode {
            Mode::Chat => self.chat.as_ref(),
            Mode::Cli => self.cli.as_ref(),
            Mode::Auto
                if self.id == Agent::Dsh
                    && env::var("TIDE_DSH_RUNTIME").as_deref() == Ok("desktop") =>
            {
                self.chat.as_ref().or(self.cli.as_ref())
            }
            Mode::Auto => self.cli.as_ref().or(self.chat.as_ref()),
        }
    }
    pub fn select_mode(&mut self, mode: Mode) {
        self.path = self.resolve_mode(mode).cloned();
    }
    pub fn source(&self) -> Option<Mode> {
        self.path.as_ref().map(|path| {
            if Some(path) == self.chat.as_ref() {
                Mode::Chat
            } else {
                Mode::Cli
            }
        })
    }
    pub fn command(&self, cwd: &Path) -> Result<Command, String> {
        let path = self
            .path
            .as_ref()
            .ok_or("所选接入方式不可用，请在设置里切换为自动或重新检测。")?;
        let mut cmd = if path.extension().is_some_and(|ext| {
            let ext = ext.to_string_lossy();
            ext.eq_ignore_ascii_case("js")
                || ext.eq_ignore_ascii_case("mjs")
                || ext.eq_ignore_ascii_case("cjs")
        }) {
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
        if self.id == Agent::Dsh && self.source() == Some(Mode::Chat) {
            cmd.env("ELECTRON_RUN_AS_NODE", "1")
                .arg("--expose-internals")
                .arg(
                    self.desktop_entry
                        .as_ref()
                        .ok_or("未找到 DSH 桌面端入口。")?,
                );
        }
        if let Some(home) = &self.dsh_runtime_home {
            if let Some(error) = &self.startup_notice {
                return Err(error.clone());
            }
            let tmp = home.join("tmp");
            std::fs::create_dir_all(&tmp).map_err(|e| format!("无法创建 DSH 临时目录：{e}"))?;
            cmd.env("DSH_HOME", home).env("TEMP", &tmp).env("TMP", &tmp);
            if let Some(catalog) = &self.dsh_catalog {
                let models = catalog.model_ids();
                let cn = models.iter().any(|m| m.starts_with("workbuddy/"));
                let global = models.iter().any(|m| m.starts_with("workbuddy-global/"));
                protect_workbuddy_cache(home)?;
                if cn != global
                    && env::var_os("WORKBUDDY_AUTH_FILE").is_none()
                    && let Some(path) = dsh_home().and_then(|root| {
                        single_workbuddy_login(&root, if cn { "cn" } else { "global" })
                    })
                {
                    cmd.env("WORKBUDDY_AUTH_FILE", path);
                }
            }
        }
        cmd.current_dir(cwd)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(runtime) = &self.codex_runtime {
            runtime.configure(&mut cmd)?;
        }
        Ok(cmd)
    }
    #[cfg(test)]
    pub fn start(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
    ) -> Result<Child, String> {
        self.start_with(cwd, session, selection, &[], Access::ReadOnly)
    }
    pub fn start_chat(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
        images: &[(String, PathBuf)],
        access: Access,
    ) -> Result<Child, String> {
        if access == Access::WorkspaceWrite {
            if self.id == Agent::Codex
                && crate::storage::low_integrity()
                    .map_err(|e| format!("无法确认 Windows 进程权限：{e}"))?
            {
                return Err("当前 Tide 受 Windows 低完整性限制，Codex 无法可靠写入。请退出后启动常规安装版，或切回只读。".into());
            }
            crate::store::check_write(cwd)?;
        }
        if self.id == Agent::Codex {
            return self
                .command(cwd)?
                .arg("app-server")
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("无法启动 Codex：{e}"));
        }
        self.start_with(cwd, session, selection, images, access)
    }
    pub fn start_with(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
        images: &[(String, PathBuf)],
        access: Access,
    ) -> Result<Child, String> {
        self.with_inputs(cwd, session, selection, images, access)?
            .spawn()
            .map_err(|e| format!("无法启动智能体：{e}"))
    }
    pub fn with_inputs(
        &self,
        cwd: &Path,
        session: Option<&str>,
        selection: &Selection,
        images: &[(String, PathBuf)],
        access: Access,
    ) -> Result<Command, String> {
        let mut cmd = self.command(cwd)?;
        let mut params = args(self.id, session, selection)?;
        if self.id == Agent::Dsh {
            if let Some(profile) = &self.dsh_profile {
                params[1] = profile.clone();
            }
            let home = self
                .dsh_runtime_home
                .clone()
                .or_else(dsh_home)
                .ok_or("未找到 DSH_HOME。")?;
            cmd.env("DSH_PERMISSION_MODE", access.mode())
                .env("TIDE_DSH_ACCESS", access.mode());
            cmd.args(params).arg("--patch").arg(stream_patch(&home)?);
            return Ok(cmd);
        }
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
                Agent::Dsh => {
                    cmd.args(params);
                }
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
    // Aggregate for an isolated workflow session, not the last streamed delta.
    pub reported_tokens: Option<u64>,
    pub dsh_policy: Option<(String, Access)>,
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
pub fn fixture_mode(tool: &mut Tool, turn: usize) {
    if let Ok(modes) = env::var("TIDE_TEST_MODES") {
        let mode = match modes.split(',').cycle().nth(turn).unwrap() {
            "chat" => Mode::Chat,
            "cli" => Mode::Cli,
            _ => panic!("use chat or cli"),
        };
        tool.select_mode(mode);
        assert_eq!(tool.source(), Some(mode), "requested runtime not found");
    }
    eprintln!(
        "{:?} turn {}: {:?} {:?}",
        tool.id,
        turn + 1,
        tool.source(),
        tool.path
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_only_falls_back_when_not_pinned() {
        let mut tool = discover()
            .into_iter()
            .find(|t| t.id == Agent::Codex)
            .unwrap();
        for cli in [true, false] {
            for chat in [true, false] {
                tool.cli = cli.then(|| "cli.exe".into());
                tool.chat = chat.then(|| "desktop.exe".into());
                tool.select_mode(Mode::Auto);
                assert_eq!(tool.path, tool.cli.clone().or(tool.chat.clone()));
                tool.select_mode(Mode::Chat);
                assert_eq!(tool.source(), chat.then_some(Mode::Chat));
                tool.select_mode(Mode::Cli);
                assert_eq!(tool.source(), cli.then_some(Mode::Cli));
            }
        }
        assert!(serde_json::from_str::<Mode>(r#""other.exe""#).is_err());
    }
    #[test]
    fn dsh_desktop_arguments_never_leak_into_cli() {
        let mut tool = discover().into_iter().find(|t| t.id == Agent::Dsh).unwrap();
        tool.cli = Some("dsh.exe".into());
        tool.chat = Some("Harness.exe".into());
        tool.desktop_entry = Some("host.js".into());
        tool.dsh_runtime_home = None;
        for mode in [Mode::Chat, Mode::Cli, Mode::Chat] {
            tool.select_mode(mode);
            let cmd = tool.command(&env::temp_dir()).unwrap();
            let desktop = mode == Mode::Chat;
            assert_eq!(cmd.get_args().count(), if desktop { 2 } else { 0 });
            assert_eq!(
                cmd.get_envs().any(|(k, _)| k == "ELECTRON_RUN_AS_NODE"),
                desktop
            );
        }
    }
    #[test]
    fn workbuddy_does_not_guess_an_account_or_overwrite_a_cache() {
        let root = env::temp_dir().join(format!("tide-wb-{}", uuid::Uuid::new_v4()));
        let dir = root.join("workbuddy-vault/cn");
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("0123456789abcdef01234567.json");
        std::fs::write(&first, "{}").unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        assert_eq!(single_workbuddy_login(&root, "cn"), Some(first.clone()));
        std::fs::write(dir.join("abcdef0123456789abcdef01.json"), "{}").unwrap();
        assert_eq!(single_workbuddy_login(&root, "cn"), None);
        assert!(protect_workbuddy_cache(&root).is_err());
        assert!(first.exists());
        let isolated = root.join("isolated");
        std::fs::create_dir(&isolated).unwrap();
        protect_workbuddy_cache(&isolated).unwrap();
        protect_workbuddy_cache(&isolated).unwrap();
        assert!(std::fs::create_dir_all(isolated.join("workbuddy-vault/cn")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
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
