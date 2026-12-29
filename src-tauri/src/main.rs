#![windows_subsystem = "windows"]
mod agents;
mod attachments;
mod catalog;
mod codex_runtime;
mod dsh;
mod notice;
mod project_files;
mod review;
mod storage;
mod store;
mod stream;
mod tasks;
mod viewer;
mod workflow;
use agents::{Access, Agent, Mode, Turn};
use catalog::{Catalog, Selection};
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::Mutex,
    thread,
};
use store::Desktop;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use workflow::{Flow, Job, Role};

type Model = Mutex<Desktop>;
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Action {
    State,
    Studio,
    Context {
        id: String,
        mode: workflow::ContextMode,
    },
    Role {
        role: Role,
    },
    Flow {
        flow: Flow,
    },
    Remove {
        kind: String,
        id: String,
    },

    Decide {
        id: String,
        turn: u64,
        node: String,
        decision: workflow::Decision,
        text: Option<String>,
    },
    Fork {
        id: String,
        message: usize,
        node: String,
        instruction: String,
    },
    Retry {
        id: String,
    },
    Scan,
    Mode {
        agent: Agent,
        mode: Mode,
    },
    Select {
        id: Option<String>,
        agent: Agent,
        selection: Selection,
    },
    Switch {
        id: String,
        agent: Agent,
    },
    Minimize,
    Maximize,
    Close,
    Stop {
        id: String,
    },
    Pick,
    Access {
        id: Option<String>,
        path: PathBuf,
        access: Access,
    },
    Project {
        path: PathBuf,
    },
    #[serde(rename = "remove_project")]
    RemoveProject {
        path: PathBuf,
        purge: bool,
        expected: usize,
    },
    New {
        flow: Option<String>,
        agent: Agent,
    },
    Popout {
        id: String,
    },
    Open {
        id: String,
    },
    Pin {
        id: String,
        pinned: bool,
    },
    Delete {
        id: String,
    },
    Rename {
        id: String,
        title: String,
    },
    Memory {
        path: PathBuf,
        text: String,
        muted: bool,
        previous: String,
    },
    TestNotice,
    Quiet {
        quiet: bool,
    },
    Rollback {
        path: PathBuf,
        key: String,
        index: Option<usize>,
    },
    Queue {
        id: String,
        key: String,
        op: tasks::Operation,
    },
    Send {
        #[serde(default)]
        queue: bool,
        source: Option<Mode>,
        context: Option<workflow::ContextMode>,
        path: PathBuf,
        access: Access,
        flow: Option<String>,
        id: Option<String>,
        agent: Agent,
        text: String,
        #[serde(default)]
        files: Vec<attachments::Upload>,
        #[serde(default)]
        retry: bool,
    },
}

fn publish(app: &AppHandle, state: &Desktop) {
    let _ = app.emit("state", state);
}

fn refresh(app: &AppHandle, desk: &mut Desktop) {
    desk.catalogs.clear();
    reload_catalogs(app, desk);
}
fn reload_catalogs(app: &AppHandle, desk: &mut Desktop) {
    let all = desk.studio_opened || desk.data.flow.is_some();
    desk.catalogs.retain(|agent, catalog| {
        catalog.refreshing = true;
        (all || *agent == desk.data.agent)
            && desk
                .tools
                .iter()
                .any(|t| t.id == *agent && t.path.is_some())
    });
    load_catalogs(app, desk, all);
}
fn load_catalogs(app: &AppHandle, desk: &mut Desktop, all: bool) {
    desk.revision += 1;
    if desk.data.cwd.as_os_str().is_empty() {
        return;
    }
    let revision = desk.revision;
    for tool in desk
        .tools
        .iter()
        .filter(|t| {
            t.path.is_some()
                && (all || t.id == desk.data.agent)
                && desk.catalogs.get(&t.id).is_none_or(|c| c.refreshing)
        })
        .cloned()
    {
        let cwd = desk.data.cwd.clone();
        let handle = app.clone();
        thread::spawn(move || {
            let catalog = Catalog::load(&tool, &cwd);
            let state = handle.state::<Model>();
            let mut desk = state.lock().unwrap();
            if desk.revision == revision {
                let catalog = catalog.refreshed(desk.catalogs.get(&tool.id));
                desk.catalogs.insert(tool.id, catalog);
                publish(&handle, &desk);
            }
        });
    }
}

// Send only the active reply while streaming. Full state is published on start and completion.
fn show_turn(app: &AppHandle, desk: &mut Desktop, id: &str, turn: &Turn) {
    let changed_session =
        turn.session.is_some() && desk.running_chat(id).unwrap().session != turn.session;
    if !turn.status.is_empty() {
        desk.runs.get_mut(id).unwrap().status = turn.status.into()
    }
    let status = desk.runs[id].status.clone();
    let c = desk.running_chat(id).unwrap();
    if changed_session {
        c.session.clone_from(&turn.session);
    }
    let index = c.messages.len() - 1;
    let m = &mut c.messages[index];
    m.text.clone_from(&turn.text);
    let started = m.progress.started;
    let model = m.progress.model.take();
    m.progress.clone_from(&turn.progress);
    m.progress.started = started;
    m.progress.model = model;
    if c.agent == Agent::Dsh {
        m.progress.usage = turn.reported_tokens;
    }
    let _ = app.emit("reply", (&c.id, index, &*m, status));
    if changed_session {
        desk.save()
    }
}
#[tauri::command]
async fn preview_change(
    window: WebviewWindow,
    app: AppHandle,
    project: PathBuf,
    key: String,
    index: usize,
) -> Result<review::Preview, String> {
    if window_cwd(&window, &app)? != project {
        return Err("项目已变化。".into());
    }
    let (review, file) = {
        let state = app.state::<Model>();
        let desk = state.lock().unwrap();
        let r = desk
            .data
            .chats
            .iter()
            .filter(|c| c.cwd == project)
            .flat_map(|c| &c.reviews)
            .find(|r| r.key == key)
            .ok_or("未找到快照。")?;
        (r.clone(), desk.file.clone())
    };
    tauri::async_runtime::spawn_blocking(move || review.preview(&file, index))
        .await
        .map_err(|_| "读取失败")?
}

// Drain only terminal transitions. No view or renderer can dispatch a duplicate.
fn settle(app: &AppHandle, desk: &mut Desktop) {
    while let Some(id) = desk.completed.pop() {
        let Some(c) = desk.data.chats.iter().find(|c| c.id == id) else {
            continue;
        };
        let Some(m) = c.messages.last() else { continue };
        let waiting = workflow::awaiting_review(m);
        let succeeded = !waiting && m.error.is_none();
        let mut status = if waiting {
            "等待人工确认"
        } else if m.error.is_some() {
            "任务未完成"
        } else {
            "任务已完成"
        };
        if succeeded && !c.queue.is_empty() && c.hold.is_none() {
            match desk.advance(&id, false) {
                Ok(jobs) => {
                    dispatch(app, jobs);
                    continue;
                }
                Err(e) => {
                    if let Some(c) = desk.data.chats.iter_mut().find(|c| c.id == id) {
                        c.pause(&e)
                    }
                    desk.save();
                    status = "消息队列已暂停";
                }
            }
        }
        if !desk.data.quiet {
            notice::show(app.clone(), id, status, false);
        }
    }
    publish(app, desk);
}
fn dispatch(app: &AppHandle, jobs: Vec<Job>) {
    for job in jobs {
        let handle = app.clone();
        if matches!(job.agent, Agent::Dsh | Agent::Codex) {
            thread::spawn(move || run_streaming(handle, job));
        } else {
            thread::spawn(move || run(handle, job));
        }
    }
}
fn run_streaming(app: AppHandle, job: Job) {
    let Job {
        agent,
        child,
        cwd,
        access,
        session,
        selection,
        input,
        images,
        index,
        generation,
        chat_id,
        ..
    } = job;
    let id = chat_id.as_str();
    let pid = child.id();
    let state = app.state::<Model>();
    let update = |turn: &Turn| {
        let mut desk = state.lock().unwrap();
        if !desk.current(id, generation, index, pid) {
            return false;
        }
        if let Some(i) = index {
            let changed_status = !turn.status.is_empty() && desk.runs[id].status != turn.status;
            if changed_status {
                desk.runs.get_mut(id).unwrap().status = turn.status.into();
            }
            let status = desk.runs[id].status.clone();
            let chat = desk.running_chat(id).unwrap();
            let message = chat.messages.len() - 1;
            let reply = &mut chat.messages[message];
            let node = &mut reply.nodes[i];
            let usage_changed = if let Some(delivery) = node.deliveries.last_mut() {
                let changed = delivery.tokens != turn.reported_tokens;
                delivery.tokens = turn.reported_tokens;
                changed
            } else {
                false
            };
            if changed_status || usage_changed || node.text != turn.text {
                node.text.clone_from(&turn.text);
                let _ = app.emit("reply", (id, message, &*reply, status));
            }
        } else {
            show_turn(&app, &mut desk, id, turn);
        }
        true
    };
    let result = if agent == Agent::Codex {
        stream::run(
            child,
            stream::Request {
                cwd,
                access,
                session,
                settings: selection,
                text: input,
                images,
            },
            update,
        )
    } else {
        dsh::run(
            child,
            &cwd,
            access,
            session.as_deref(),
            &selection,
            &input,
            &images,
            update,
        )
        .and_then(|turn| {
            if turn.complete && !turn.text.trim().is_empty() {
                Ok(())
            } else {
                Err(turn.error.unwrap_or_else(|| "DSH 未返回完整答复。".into()))
            }
        })
    };
    let mut desk = state.lock().unwrap();
    if !desk.current(id, generation, index, pid) {
        return;
    }
    let error = result.err();
    let next = if let Some(i) = index {
        desk.complete_node(id, i, error)
    } else {
        desk.finish(id, error);
        vec![]
    };
    settle(&app, &mut desk);
    drop(desk);
    dispatch(&app, next);
}
fn run(app: AppHandle, job: Job) {
    let Job {
        mut child,
        agent,
        input,
        index,
        generation,
        chat_id,
        ..
    } = job;
    let id = chat_id.as_str();
    let current = |desk: &Desktop, pid: u32| desk.current(id, generation, index, pid);
    let pid = child.id();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let writer = thread::spawn(move || writeln!(stdin, "{input}"));
    let errors = thread::spawn(move || {
        let mut tail = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if !line.is_empty() {
                tail = line.chars().take(600).collect();
            }
        }
        tail
    });
    let mut turn = Turn::default();
    let state = app.state::<Model>();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        turn.accept(agent, &line);
        let mut desk = state.lock().unwrap();
        if !current(&desk, pid) {
            break;
        }
        if let Some(i) = index {
            let status = desk.runs[id].status.clone();
            let chat = desk.running_chat(id).unwrap();
            let index = chat.messages.len() - 1;
            let reply = &mut chat.messages[index];
            let n = &mut reply.nodes[i];
            if n.text != turn.text {
                n.text.clone_from(&turn.text);
                let _ = app.emit("reply", (id, index, &*reply, status));
            }
            continue;
        }
        show_turn(&app, &mut desk, id, &turn);
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    let stderr = errors.join().unwrap_or_default();
    let _ = writer.join();
    let mut desk = state.lock().unwrap();
    if !current(&desk, pid) {
        return;
    }
    let error = if ok && turn.complete && !turn.text.trim().is_empty() {
        None
    } else {
        Some(turn.error.unwrap_or_else(|| {
            if stderr.is_empty() {
                "没有收到完整回复，请检查 CLI 登录和网络连接。".into()
            } else {
                stderr
            }
        }))
    };
    let next = if let Some(i) = index {
        desk.complete_node(id, i, error)
    } else {
        desk.finish(id, error);
        vec![]
    };
    settle(&app, &mut desk);
    drop(desk);
    dispatch(&app, next);
}

#[tauri::command]
async fn attachment(app: AppHandle, id: String) -> Result<String, String> {
    app.state::<Model>().lock().unwrap().read_attachment(&id)
}
fn window_cwd(window: &WebviewWindow, app: &AppHandle) -> Result<PathBuf, String> {
    Ok({
        let state = app.state::<Model>();
        let desk = state.lock().unwrap();
        if let Some(id) = window.label().strip_prefix("chat-") {
            desk.data
                .chats
                .iter()
                .find(|c| c.id == id)
                .ok_or("对话已删除。")?
                .cwd
                .clone()
        } else {
            desk.data.cwd.clone()
        }
    })
}

// This is an explicit user export, not an agent tool. Only the native dialog
// can supply the destination; never accept a model-suggested filesystem path.
#[tauri::command]
async fn export_text(
    window: WebviewWindow,
    app: AppHandle,
    text: String,
    code: bool,
) -> Result<bool, String> {
    let cwd = window_cwd(&window, &app)?;
    let mut dialog = rfd::FileDialog::new()
        .set_parent(&window)
        .set_title(if code { "另存代码" } else { "另存回复" })
        .set_file_name(if code { "代码.txt" } else { "回复.md" });
    if cwd.is_dir() {
        dialog = dialog.set_directory(&cwd);
    }
    let Some(path) = dialog.save_file() else {
        return Ok(false);
    };
    std::fs::write(path, text).map_err(|e| format!("保存失败，请选择可写文件夹：{e}"))?;
    Ok(true)
}

#[tauri::command]
async fn browse_project(
    window: WebviewWindow,
    app: AppHandle,
    project: PathBuf,
    relative: String,
) -> Result<project_files::View, String> {
    let cwd = window_cwd(&window, &app)?;
    if project != cwd {
        return Err("项目已切换，请重新打开文件列表。".into());
    }
    let view = tauri::async_runtime::spawn_blocking(move || project_files::browse(&cwd, &relative))
        .await
        .map_err(|_| "项目文件读取失败。")??;
    if window_cwd(&window, &app)? != project {
        return Err("项目已切换。".into());
    }
    Ok(view)
}

#[tauri::command]
async fn references(window: WebviewWindow, app: AppHandle) -> Result<Vec<String>, String> {
    let cwd = window_cwd(&window, &app)?;
    if cwd.as_os_str().is_empty() {
        return Err("请先添加项目文件夹。".into());
    }
    let dir = cwd.canonicalize().map_err(|_| "工作目录不存在。")?;
    let paths = rfd::FileDialog::new()
        .set_title("引用项目文件（只插入相对路径）")
        .set_directory(&cwd)
        .set_parent(&window)
        .pick_files()
        .unwrap_or_default();
    paths
        .into_iter()
        .map(|p| {
            let path = p.canonicalize().map_err(|_| "找不到所选文件。")?;
            let relative = path
                .strip_prefix(&dir)
                .map_err(|_| "请只选择当前项目目录内的文件。")?;
            Ok(relative.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}
#[tauri::command]
async fn act(action: Action, window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    let state = app.state::<Model>();
    if window.label().starts_with("viewer-") || window.label().starts_with("notice-") {
        return Err("通知窗口不能执行此操作。".into());
    }
    let pinned = window.label().strip_prefix("chat-");
    if let Some(target) = pinned {
        match &action {
            Action::State | Action::Maximize | Action::Minimize | Action::Close => (),
            Action::Send { id: Some(id), .. }
            | Action::Access { id: Some(id), .. }
            | Action::Decide { id, .. }
            | Action::Retry { id }
            | Action::Queue { id, .. }
            | Action::Stop { id }
                if id == target =>
            {
                ()
            }
            _ => return Err("请在主窗口完成此操作。".into()),
        }
    }
    match action {
        Action::Popout { id } => {
            let title = state
                .lock()
                .unwrap()
                .data
                .chats
                .iter()
                .find(|c| c.id == id)
                .ok_or("对话不存在。")?
                .title
                .clone();
            let label = format!("chat-{id}");
            if let Some(existing) = app.get_webview_window(&label) {
                let _ = existing.unminimize();
                return existing.set_focus().map_err(|e| e.to_string());
            }
            tauri::WebviewWindowBuilder::new(
                &app,
                label,
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title(format!("{title} · Tide"))
            .data_directory(app.state::<storage::Storage>().webview.clone())
            .inner_size(840., 760.)
            .min_inner_size(580., 500.)
            .decorations(false)
            .disable_drag_drop_handler()
            .initialization_script(format!("window.tideChat={};", serde_json::json!(id)))
            .build()
            .map_err(|e| e.to_string())?;
            return Ok(());
        }
        Action::Minimize => return window.minimize().map_err(|e| e.to_string()),
        Action::Maximize => {
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize()
            } else {
                window.maximize()
            }
            .map_err(|e| e.to_string())?;
            return Ok(());
        }
        Action::Close => return window.close().map_err(|e| e.to_string()),
        Action::Pick => {
            let dir = state.lock().unwrap().data.cwd.clone();
            let mut dialog = rfd::FileDialog::new()
                .set_title("添加项目文件夹")
                .set_parent(&window);
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_folder() {
                let mut desk = state.lock().unwrap();
                desk.choose_dir(&path);
                refresh(&app, &mut desk);
                desk.save();
                publish(&app, &desk);
            }
            return Ok(());
        }
        Action::Project { ref path } => {
            let path = dunce::canonicalize(path).map_err(|_| "项目文件夹不存在，请重新添加。")?;
            if !path.is_dir() {
                return Err("所选项目路径不是文件夹。".into());
            }
            let selected = path.to_string_lossy().to_lowercase();
            let mut desk = state.lock().unwrap();
            if !desk.data.projects.iter().any(|project| {
                dunce::canonicalize(&project.path)
                    .unwrap_or_else(|_| project.path.clone())
                    .to_string_lossy()
                    .to_lowercase()
                    == selected
            }) {
                return Err("项目已从列表移除，请重新添加文件夹。".into());
            }
            let changed = desk.data.cwd != path;
            desk.data.cwd = path;
            desk.data.active = None;
            desk.data.flow = None;
            desk.save();
            if changed {
                refresh(&app, &mut desk);
            }
            publish(&app, &desk);
            return Ok(());
        }
        _ => {}
    }
    // Resolve a detached window's model in its own directory, outside the state lock.
    let local_catalog = if let (
        Some(id),
        Action::Send {
            flow: None,
            queue: false,
            ..
        },
    ) = (pinned, &action)
    {
        let (tool, cwd) = {
            let desk = state.lock().unwrap();
            desk.available(Some(id))?;
            let c = desk
                .data
                .chats
                .iter()
                .find(|c| c.id == id)
                .ok_or("对话不存在。")?;
            (
                desk.tools
                    .iter()
                    .find(|t| t.id == c.agent)
                    .ok_or("未检测到智能体")?
                    .clone(),
                c.cwd.clone(),
            )
        };
        Some((Catalog::load(&tool, &cwd), tool.path))
    } else {
        None
    };
    let mut desk = state.lock().unwrap();
    if let Action::Decide { id, .. } | Action::Retry { id } | Action::Fork { id, .. } = &action {
        if pinned.or(desk.data.active.as_deref()) != Some(id.as_str()) {
            return Err("对话已切换。".into());
        }
    }
    let previous = (desk.data.agent, desk.data.cwd.clone());
    match action {
        Action::State => {
            if desk.revision == 0 {
                refresh(&app, &mut desk);
            }
        }
        Action::RemoveProject {
            path,
            purge,
            expected,
        } => {
            desk.remove_project(&path, purge, expected)?;
        }
        Action::Access { id, path, access } => {
            let cwd = match pinned {
                Some(target) => {
                    &desk
                        .data
                        .chats
                        .iter()
                        .find(|c| c.id == target)
                        .ok_or("对话已删除。")?
                        .cwd
                }
                None => &desk.data.cwd,
            };
            if pinned.or(desk.data.active.as_deref()) != id.as_deref() || cwd != &path {
                return Err("项目已切换，请重新选择权限。".into());
            }
            desk.set_access(&path, access)?;
        }
        Action::Context { id, mode } => {
            if desk.data.active.as_deref() != Some(id.as_str()) {
                return Err("对话已切换，请重新选择。".into());
            }
            desk.set_context(&id, mode)?;
        }
        Action::Studio => {
            if !desk.studio_opened {
                desk.studio_opened = true;
                load_catalogs(&app, &mut desk, true);
            }
        }
        Action::Role { role } => {
            desk.save_role(role)?;
            desk.save();
        }
        Action::Flow { flow } => {
            desk.data.library.save_flow(flow)?;
            desk.save();
        }
        Action::Remove { kind, id } => {
            desk.data.library.remove(&kind, &id)?;
            if kind == "flow" && desk.data.flow.as_ref() == Some(&id) {
                desk.data.flow = None;
            }
            desk.save();
        }
        Action::Decide {
            id,
            turn,
            node,
            decision,
            text,
        } => dispatch(&app, desk.decide(&id, turn, &node, decision, text)?),
        Action::Fork {
            id,
            message,
            node,
            instruction,
        } => dispatch(&app, desk.fork_node(&id, message, &node, instruction)?),
        Action::Retry { id } => {
            dispatch(&app, desk.retry(&id)?);
        }
        Action::Scan => {
            desk.rescan();
            reload_catalogs(&app, &mut desk);
        }
        Action::Mode { agent, mode } => {
            desk.set_mode(agent, mode)?;
            let all = desk.studio_opened || desk.data.flow.is_some();
            load_catalogs(&app, &mut desk, all);
        }
        Action::Select {
            id,
            agent,
            selection,
        } => {
            if id != desk.data.active || agent != desk.data.agent {
                return Err("对话已切换，请重新选择。".into());
            }
            if id.as_ref().is_some_and(|id| desk.runs.contains_key(id)) {
                return Err("请等待当前回复完成。".into());
            }
            desk.catalogs
                .get(&agent)
                .ok_or("正在读取模型，请稍候。")?
                .resolve(agent, &selection)?;
            desk.select(selection);
            desk.save();
        }
        Action::Switch { id, agent } => {
            if desk.data.active.as_deref() != Some(id.as_str()) {
                return Err("对话已切换，请重新选择。".into());
            }
            if desk.runs.contains_key(&id) {
                return Err("请等待当前回复完成。".into());
            }
            desk.switch_agent(&id, agent)?;
            desk.save();
        }
        Action::Stop { id } => desk.stop(&id),
        Action::New { agent, flow } => {
            if let Some(id) = &flow {
                if !desk.data.library.flows.iter().any(|f| f.id == *id) {
                    return Err("编排不存在。".into());
                }
                if !desk.studio_opened {
                    desk.studio_opened = true;
                    load_catalogs(&app, &mut desk, true);
                }
            }
            desk.data.flow = flow;
            desk.data.agent = agent;
            desk.data.active = None;
            desk.save();
        }
        Action::Open { id } => {
            let d = &mut desk.data;
            let c = d.chats.iter().find(|c| c.id == id).ok_or("对话不存在")?;
            d.active = Some(id);
            d.flow = None;
            d.cwd = c.cwd.clone();
            d.agent = c.agent;
            desk.save();
        }
        Action::Rename { id, title } => {
            if let Some(c) = desk.data.chats.iter_mut().find(|c| c.id == id) {
                if !title.trim().is_empty() {
                    c.title = title.trim().chars().take(80).collect();
                    desk.save();
                }
            }
        }
        Action::Pin { id, pinned } => desk.pin_chat(&id, pinned)?,
        Action::Delete { id } => {
            if desk.runs.contains_key(&id) {
                return Err("请先停止生成。".into());
            }
            let removed = desk
                .data
                .chats
                .iter()
                .filter(|c| c.id == id)
                .flat_map(|c| {
                    c.messages
                        .iter()
                        .flat_map(|m| m.files.clone())
                        .chain(c.queue.iter().flat_map(|q| q.files.clone()))
                })
                .collect();
            let reviews = desk
                .data
                .chats
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.reviews.clone())
                .unwrap_or_default();
            desk.data.chats.retain(|c| c.id != id);
            if desk.data.active == Some(id) {
                desk.data.active = None;
            }
            desk.save();
            if desk.warning.is_none() {
                for r in reviews {
                    r.discard(&desk.file)
                }
                desk.remove_files(removed)
            }
        }
        Action::Memory {
            path,
            text,
            muted,
            previous,
        } => {
            if desk.data.cwd != path {
                return Err("项目已切换。".into());
            }
            desk.memory(&path, text, muted, &previous)?;
        }
        Action::TestNotice => notice::show(
            app.clone(),
            desk.data.active.clone().unwrap_or_else(|| "test".into()),
            "测试提醒",
            true,
        ),
        Action::Quiet { quiet } => {
            desk.data.quiet = quiet;
            desk.save();
        }
        Action::Rollback { path, key, index } => desk.rollback(&path, &key, index)?,
        Action::Queue { id, key, op } => {
            if pinned.or(desk.data.active.as_deref()) != Some(id.as_str()) {
                return Err("对话已切换。".into());
            }
            dispatch(&app, desk.queue_op(&id, &key, op)?)
        }
        Action::Send {
            queue,
            source,
            context,
            path,
            access,
            files,
            retry,
            id,
            agent,
            text,
            flow,
        } => {
            if !queue {
                desk.available(id.as_deref())?;
            }
            let d = &desk.data;
            let current = d.chats.iter().find(|c| Some(&c.id) == id.as_ref());
            if pinned.or(d.active.as_deref()) != id.as_deref()
                || (id.is_some() && current.is_none())
                || current.map_or(d.agent, |c| c.agent) != agent
            {
                return Err("对话已切换，请重新发送。".into());
            }
            let cwd = current.map_or_else(|| d.cwd.clone(), |c| c.cwd.clone());
            if path != cwd {
                return Err("项目已切换，请确认当前项目后再发送。".into());
            }
            if desk.access_for(&cwd)? != access {
                return Err("工作区权限已变化，请确认后重新发送。".into());
            }
            let batch = desk.prepare_for(id.as_deref(), files, retry)?;
            let text = if text.trim().is_empty() && !batch.files.is_empty() {
                "请分析所附文件并概括主要内容。".into()
            } else {
                text.trim().to_owned()
            };
            if text.is_empty() || text.chars().count() > 50000 {
                return Err("请输入 1 至 50000 个字符。".into());
            }
            if !cwd.is_dir() {
                return Err("工作目录不存在，请重新选择。".into());
            }
            let expected = match current {
                Some(c) => c.workflow.as_ref().map(|f| &f.id),
                None => d.flow.as_ref(),
            };
            if expected != flow.as_ref() {
                return Err("编排已切换，请重新发送。".into());
            }
            if queue {
                desk.enqueue(
                    id.as_deref().ok_or("请先开始对话。")?,
                    text,
                    batch,
                    access,
                    source,
                    context,
                )?;
            } else if let Some(flow) = flow {
                dispatch(&app, desk.launch_context(id, &flow, &text, batch, context)?);
            } else {
                dispatch(
                    &app,
                    desk.ordinary(
                        id,
                        cwd,
                        agent,
                        access,
                        source,
                        &text,
                        batch,
                        local_catalog,
                        None,
                    )?,
                );
            }
        }
        _ => unreachable!(),
    }
    if previous.0 != desk.data.agent || previous.1 != desk.data.cwd {
        refresh(&app, &mut desk);
    }
    settle(&app, &mut desk);
    Ok(())
}

fn main() {
    let result = tauri::Builder::default()
        .setup(|app| {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let dir = app.path().app_local_data_dir().map_err(|error| {
                    std::io::Error::other(format!("无法确定 Tide 数据目录：{error}"))
                })?;
                let storage = storage::Storage::open(&dir, &app.config().identifier)
                    .map_err(|e| std::io::Error::other(format!("无法准备 Tide 本机数据：{e}")))?;
                let exe = std::env::current_exe()?;
                let mut cwd = exe.parent().unwrap().to_path_buf();
                if cwd.ends_with("release") {
                    cwd.pop();
                }
                if cwd.ends_with("target") {
                    cwd.pop();
                    cwd.pop();
                }
                let mut desktop = Desktop::load(storage.file.clone(), cwd).map_err(|error| {
                    std::io::Error::other(format!(
                        "无法读取 Tide 对话数据 {}：{error}",
                        storage.file.display()
                    ))
                })?;
                desktop.restricted = storage.restricted;
                desktop.warning = storage.warning.clone();
                let webview = storage.webview.clone();
                app.manage(viewer::Viewers::default());
                app.manage(storage);
                app.manage(Mutex::new(desktop));
                let window = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|window| window.label == "main")
                    .ok_or(tauri::Error::WindowNotFound)?;
                tauri::WebviewWindowBuilder::from_config(app, window)
                    .and_then(|builder| builder.data_directory(webview.clone()).build())
                    .map_err(|error| {
                        std::io::Error::other(format!(
                            "无法创建 Tide 窗口（WebView2 目录 {}）：{error}",
                            webview.display()
                        ))
                    })?;
                Ok(())
            })();
            if let Err(error) = result {
                rfd::MessageDialog::new()
                    .set_title("Tide")
                    .set_description(format!("Tide 启动失败：{error}"))
                    .show();
                app.handle().exit(1);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            act,
            browse_project,
            viewer::open_viewer,
            viewer::viewer_read,
            viewer::viewer_control,
            preview_change,
            notice::open_notice,
            references,
            attachment,
            export_text
        ])
        .on_window_event(|window, event| {
            let Some(state) = window.try_state::<Model>() else {
                return;
            };
            if window.label().starts_with("viewer-") {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    viewer::destroy(window.app_handle(), window.label());
                }
                return;
            }
            if window.label() != "main" {
                if matches!(event, tauri::WindowEvent::Resized(_)) {
                    let _ = window.emit_to(
                        window.label(),
                        "chat-maximized",
                        window.is_maximized().unwrap_or(false),
                    );
                }
                return;
            }
            match event {
                tauri::WindowEvent::Destroyed => {
                    window.app_handle().exit(0);
                }
                tauri::WindowEvent::CloseRequested { .. } => state.lock().unwrap().stop_all(),
                tauri::WindowEvent::Resized(_) => {
                    let max = window.is_maximized().unwrap_or(false);
                    let mut desk = state.lock().unwrap();
                    if desk.maximized != max {
                        desk.maximized = max;
                        publish(window.app_handle(), &desk);
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        rfd::MessageDialog::new()
            .set_title("Tide")
            .set_description(e.to_string())
            .show();
    }
}
