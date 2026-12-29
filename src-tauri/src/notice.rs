use crate::{Model, publish, refresh, storage};
use std::{thread, time::Duration};
use tauri::{AppHandle, Manager, WebviewWindow};

// One lightweight, non-activating desktop card. No message content or titles.
pub fn show(app: AppHandle, id: String, status: &'static str, test: bool) {
    thread::spawn(move || {
        let Some(main) = app.get_webview_window("main") else {
            return;
        };
        if !test
            && app
                .webview_windows()
                .values()
                .any(|w| w.is_focused().unwrap_or(false))
        {
            return;
        }
        let label = format!("notice-{}-{id}", uuid::Uuid::new_v4().simple());
        let slot = app
            .webview_windows()
            .keys()
            .filter(|l| l.starts_with("notice-"))
            .count()
            % 4;
        let mut builder = tauri::WebviewWindowBuilder::new(
            &app,
            label,
            tauri::WebviewUrl::App("index.html".into()),
        )
        .data_directory(app.state::<storage::Storage>().webview.clone())
        .initialization_script(format!("window.tideNotice={};", serde_json::json!(status)))
        .inner_size(300., 86.)
        .resizable(false)
        .decorations(false)
        .focused(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .title("Tide");
        if let Ok(Some(m)) = main.current_monitor() {
            let a = m.work_area();
            let scale = m.scale_factor();
            builder = builder.position(
                (a.position.x as f64 + a.size.width as f64) / scale - 316.,
                (a.position.y as f64 + a.size.height as f64) / scale - 102. - slot as f64 * 96.,
            );
        }
        if let Ok(card) = builder.build() {
            thread::sleep(Duration::from_secs(9));
            let _ = card.close();
        } else {
            let _ = main.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    });
}
#[tauri::command]
pub async fn open_notice(
    window: WebviewWindow,
    app: AppHandle,
    dismiss: bool,
) -> Result<(), String> {
    let (_, id) = window
        .label()
        .strip_prefix("notice-")
        .and_then(|s| s.split_once('-'))
        .ok_or("无效窗口")?;
    if !dismiss {
        if let Some(main) = app.get_webview_window("main") {
            {
                let state = app.state::<Model>();
                let mut desk = state.lock().unwrap();
                if let Some(c) = desk.data.chats.iter().find(|c| c.id == id) {
                    let (cwd, agent) = (c.cwd.clone(), c.agent);
                    desk.data.cwd = cwd;
                    desk.data.agent = agent;
                    desk.data.active = Some(id.into());
                    desk.data.flow = None;
                    desk.save();
                    refresh(&app, &mut desk);
                    publish(&app, &desk);
                    let _ = tauri::Emitter::emit_to(&app, "main", "notice-open", ());
                }
            }
            let _ = main.unminimize();
            let _ = main.set_focus();
        }
    }
    window.close().map_err(|e| e.to_string())
}
