#![windows_subsystem = "windows"]
mod agents;
mod attachments;
mod catalog;
mod store;
mod stream;
mod workflow;
use agents::{Agent, Turn};
use catalog::{Catalog, Selection};
use serde::Deserialize;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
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

    Retry {
        id: String,
    },
    Scan,
    Select {
        id: Option<String>,
        agent: Agent,
        selection: Selection,
    },
    Minimize,
    Maximize,
    Close,
    Stop,
    Pick,
    New {
        flow: Option<String>,
        agent: Agent,
    },
    Open {
        id: String,
    },
    Delete {
        id: String,
    },
    Rename {
        id: String,
        title: String,
    },
    Send {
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
    load_catalogs(app, desk, desk.studio_opened || desk.data.flow.is_some());
}
fn load_catalogs(app: &AppHandle, desk: &mut Desktop, all: bool) {
    desk.revision += 1;
    let revision = desk.revision;
    for tool in desk
        .tools
        .iter()
        .filter(|t| {
            t.path.is_some()
                && (all || t.id == desk.data.agent)
                && !desk.catalogs.contains_key(&t.id)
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
                desk.catalogs.insert(tool.id, catalog);
                publish(&handle, &desk);
            }
        });
    }
}

// Send only the active reply while streaming. Full state is published on start and completion.
fn show_turn(app: &AppHandle, desk: &mut Desktop, turn: &Turn) {
    let changed_session =
        turn.session.is_some() && desk.running_chat().unwrap().session != turn.session;
    if !turn.status.is_empty() {
        desk.status = turn.status.into()
    }
    let status = desk.status.clone();
    let c = desk.running_chat().unwrap();
    if changed_session {
        c.session.clone_from(&turn.session);
    }
    let index = c.messages.len() - 1;
    let m = &mut c.messages[index];
    m.text.clone_from(&turn.text);
    let started = m.progress.started;
    m.progress.clone_from(&turn.progress);
    m.progress.started = started;
    let _ = app.emit("reply", (&c.id, index, &*m, status));
    if changed_session {
        desk.save()
    }
}
fn codex(app: AppHandle, child: std::process::Child, req: stream::Request, generation: u64) {
    let state = app.state::<Model>();
    let pid = child.id();
    let result = stream::run(child, req, |turn| {
        let mut desk = state.lock().unwrap();
        if desk.pid != Some(pid) || desk.generation != generation {
            return false;
        }
        show_turn(&app, &mut desk, turn);
        true
    });
    let mut desk = state.lock().unwrap();
    if desk.pid == Some(pid) && desk.generation == generation {
        desk.finish(result.err());
        publish(&app, &desk);
    }
}

fn dispatch(app: &AppHandle, jobs: Vec<Job>) {
    for job in jobs {
        let handle = app.clone();
        thread::spawn(move || run(handle, job));
    }
}
fn run(app: AppHandle, job: Job) {
    let Job {
        mut child,
        agent,
        input,
        index,
        generation,
    } = job;
    let current = |desk: &Desktop, pid: u32| {
        desk.generation == generation
            && match index {
                Some(i) => desk.branches.get(&i) == Some(&pid),
                None => desk.pid == Some(pid),
            }
    };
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
            let chat = desk.running_chat().unwrap();
            let n = &mut chat.messages.last_mut().unwrap().nodes[i];
            if n.text != turn.text {
                n.text.clone_from(&turn.text);
                publish(&app, &desk);
            }
            continue;
        }
        show_turn(&app, &mut desk, &turn);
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
        desk.complete_node(i, error)
    } else {
        desk.finish(error);
        vec![]
    };
    publish(&app, &desk);
    drop(desk);
    dispatch(&app, next);
}

#[tauri::command]
async fn attachment(app: AppHandle, id: String) -> Result<String, String> {
    app.state::<Model>().lock().unwrap().read_attachment(&id)
}
#[tauri::command]
async fn references(window: WebviewWindow, app: AppHandle) -> Result<Vec<String>, String> {
    let cwd = app.state::<Model>().lock().unwrap().data.cwd.clone();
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
    match action {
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
            let folder = rfd::FileDialog::new()
                .set_title("选择工作目录")
                .set_directory(dir)
                .set_parent(&window)
                .pick_folder();
            if let Some(path) = folder {
                let mut desk = state.lock().unwrap();
                desk.choose_dir(&path);
                refresh(&app, &mut desk);
                desk.save();
                publish(&app, &desk);
            }
            return Ok(());
        }
        _ => {}
    }
    let mut desk = state.lock().unwrap();
    let previous = (desk.data.agent, desk.data.cwd.clone());
    match action {
        Action::State => {
            if desk.revision == 0 {
                refresh(&app, &mut desk);
            }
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
        Action::Retry { id } => {
            dispatch(&app, desk.retry(&id)?);
        }
        Action::Scan => {
            desk.tools = agents::discover();
            refresh(&app, &mut desk);
        }
        Action::Select {
            id,
            agent,
            selection,
        } => {
            if id != desk.data.active || agent != desk.data.agent {
                return Err("对话已切换，请重新选择。".into());
            }
            if id.is_some() && id == desk.running {
                return Err("请等待当前回复完成。".into());
            }
            desk.catalogs
                .get(&agent)
                .ok_or("正在读取模型，请稍候。")?
                .resolve(agent, &selection)?;
            desk.select(selection);
            desk.save();
        }
        Action::Stop => desk.stop(),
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
        Action::Delete { id } => {
            if desk.running.as_ref() == Some(&id) {
                return Err("请先停止生成。".into());
            }
            let removed = desk
                .data
                .chats
                .iter()
                .filter(|c| c.id == id)
                .flat_map(|c| &c.messages)
                .flat_map(|m| m.files.clone())
                .collect();
            desk.data.chats.retain(|c| c.id != id);
            if desk.data.active == Some(id) {
                desk.data.active = None;
            }
            desk.save();
            if desk.warning.is_none() {
                desk.remove_files(removed)
            }
        }
        Action::Send {
            files,
            retry,
            id,
            agent,
            text,
            flow,
        } => {
            if desk.running.is_some() {
                return Err("请等待当前对话完成。".into());
            }
            let d = &desk.data;
            if d.active != id || d.agent != agent {
                return Err("对话已切换，请重新发送。".into());
            }
            let batch = desk.prepare(files, retry)?;
            let text = if text.trim().is_empty() && !batch.files.is_empty() {
                "请分析所附文件并概括主要内容。".into()
            } else {
                text.trim().to_owned()
            };
            if text.is_empty() || text.chars().count() > 50000 {
                return Err("请输入 1 至 50000 个字符。".into());
            }
            if !d.cwd.is_dir() {
                return Err("工作目录不存在，请重新选择。".into());
            }
            let expected = d
                .chats
                .iter()
                .find(|c| Some(&c.id) == id.as_ref())
                .and_then(|c| c.workflow.as_ref())
                .map(|f| &f.id)
                .or(d.flow.as_ref());
            if expected != flow.as_ref() {
                return Err("编排已切换，请重新发送。".into());
            }
            if let Some(flow) = flow {
                dispatch(&app, desk.launch_with(&flow, &text, batch)?);
                publish(&app, &desk);
                return Ok(());
            }
            let session = if let Some(id) = id {
                let c = d.chats.iter().find(|c| c.id == id).ok_or("对话不存在")?;

                if c.session.is_none()
                    && c.messages
                        .iter()
                        .any(|m| m.role == "assistant" && m.error.is_none())
                {
                    return Err("该智能体未返回可恢复的会话 ID，请新建对话。".into());
                }
                c.session.as_deref()
            } else {
                None
            };
            let tool = desk
                .tools
                .iter()
                .find(|t| t.id == agent)
                .ok_or("未检测到智能体")?;
            let choice = desk.selection();
            let settings = match desk.catalogs.get(&agent) {
                Some(catalog) => catalog.resolve(agent, &choice)?,
                None if choice == Selection::default() && session.is_none() => choice,
                None => return Err("正在读取模型，请稍候。".into()),
            };
            attachments::supported(&batch.files, agent, &settings, desk.catalogs.get(&agent))?;
            let payload =
                attachments::Payload::load(&desk.attachment_dir(), &batch.files, text.clone())?;
            if agent == Agent::Codex {
                let req = stream::Request {
                    cwd: d.cwd.clone(),
                    session: session.map(str::to_owned),
                    settings,
                    images: payload.images_as_data()?,
                    text: payload.text,
                };
                let child = tool
                    .command(&d.cwd)?
                    .arg("app-server")
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| format!("无法启动 Codex：{e}"))?;
                desk.begin_with(Some(child.id()), &text, batch.commit());
                desk.save();
                publish(&app, &desk);
                let generation = desk.generation;
                let handle = app.clone();
                thread::spawn(move || codex(handle, child, req, generation));
                return Ok(());
            }
            let input = payload.cli_input(agent)?;
            let child = tool.start_with(&d.cwd, session, &settings, &payload.images)?;
            desk.begin_with(Some(child.id()), &text, batch.commit());
            desk.save();
            dispatch(
                &app,
                vec![Job {
                    child,
                    agent,
                    input,
                    index: None,
                    generation: desk.generation,
                }],
            );
        }
        _ => unreachable!(),
    }
    if previous.0 != desk.data.agent || previous.1 != desk.data.cwd {
        refresh(&app, &mut desk);
    }
    publish(&app, &desk);
    Ok(())
}

fn main() {
    let result = tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_local_data_dir()?;
            fs::create_dir_all(&dir)?;
            let lock = fs::File::create(dir.join("tide.lock"))?;
            lock.try_lock()
                .map_err(|_| "Tide 已在运行，请切换到已打开的窗口。")?;
            app.manage(lock);
            let exe = std::env::current_exe()?;
            let mut cwd = exe.parent().unwrap().to_path_buf();
            if cwd.ends_with("release") {
                cwd.pop();
            }
            if cwd.ends_with("target") {
                cwd.pop();
                cwd.pop();
            }
            app.manage(Mutex::new(Desktop::load(
                dir.join("conversations.json"),
                cwd,
            )?));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![act, references, attachment])
        .on_window_event(|window, event| {
            let Some(state) = window.try_state::<Model>() else {
                return;
            };
            match event {
                tauri::WindowEvent::CloseRequested { .. } => state.lock().unwrap().stop(),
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
