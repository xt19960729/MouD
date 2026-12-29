//! Trusted Tauri toolbar, separate native WebView2 surface for untrusted pages.
//! The latter has its own profile, no Tauri initializers, commands or event bus.
use crate::{
    project_files::{self, View},
    storage::Storage,
    window_cwd,
};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Manager, Url, WebviewWindow};
use wry::{
    Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
    http::Response,
};

const HTML_LIMIT: usize = 2 * 1024 * 1024;
const BAD_URL: &str = "仅支持 HTTP / HTTPS 网页，不支持文件协议、内置地址或带账号密码的网址。";
type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    Web { url: String },
    File { project: PathBuf, relative: String },
    Html { text: String },
}
#[derive(Default)]
pub struct Viewers(Mutex<HashMap<String, Arc<Target>>>);

fn address(input: &str) -> Result<String> {
    let raw = input.trim();
    if raw.len() > 8192 || raw.contains(['\\', '\r', '\n', '\t']) || raw.is_empty() {
        return Err(BAD_URL.into());
    }
    let url = Url::parse(raw).map_err(|_| BAD_URL)?;
    let host = url.host_str().ok_or(BAD_URL)?.trim_end_matches('.');
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || host.is_empty()
        || host.ends_with(".localhost")
        || matches!(host, "tauri" | "ipc")
    {
        return Err(BAD_URL.into());
    }
    Ok(url.to_string())
}
fn html_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".html") || p.ends_with(".htm")
}
impl Target {
    fn read(&self) -> Result<View> {
        match self {
            Self::File { project, relative } => project_files::preview(project, relative),
            Self::Html { text } => Ok(View::Text {
                data: text.clone(),
                clipped: false,
            }),
            Self::Web { .. } => Err("网页不读取本机文件。".into()),
        }
    }
    fn local_path(&self) -> Option<&str> {
        match self {
            Self::File { relative, .. } if html_path(relative) => Some(relative),
            Self::Html { .. } => Some("index.html"),
            _ => None,
        }
    }
}
fn target(window: &WebviewWindow) -> Result<Arc<Target>> {
    window
        .state::<Viewers>()
        .0
        .lock()
        .unwrap()
        .get(window.label())
        .cloned()
        .ok_or("预览窗口已关闭。".into())
}

#[tauri::command]
pub async fn open_viewer(window: WebviewWindow, app: AppHandle, mut request: Target) -> Result<()> {
    if window.label() != "main" && !window.label().starts_with("chat-") {
        return Err("请从对话窗口打开预览。".into());
    }
    let (kind, name, url) = match &mut request {
        Target::Web { url } => {
            if !url.is_empty() {
                *url = address(url)?
            }
            ("web", "浏览器".to_string(), url.clone())
        }
        Target::Html { text } => {
            if text.is_empty() || text.len() > HTML_LIMIT {
                return Err("仅支持 2 MiB 以内的 HTML 代码。".into());
            }
            ("html", "对话中的 HTML".into(), String::new())
        }
        Target::File { project, relative } => {
            if window_cwd(&window, &app)? != *project {
                return Err("项目已切换，请重新打开文件。".into());
            }
            let path = project_files::resolve(project, relative)?;
            if !path.is_file() {
                return Err("请选择项目中的文件。".into());
            }
            (
                if html_path(relative) { "html" } else { "file" },
                relative.clone(),
                String::new(),
            )
        }
    };
    let id = format!("viewer-{}", uuid::Uuid::new_v4());
    let init = serde_json::json!({"kind":kind,"name":name,"url":url});
    let views = app.state::<Viewers>();
    views
        .0
        .lock()
        .unwrap()
        .insert(id.clone(), Arc::new(request));
    let built =
        tauri::WebviewWindowBuilder::new(&app, &id, tauri::WebviewUrl::App("index.html".into()))
            .title(format!("{name} · Tide"))
            .inner_size(1000., 740.)
            .min_inner_size(560., 380.)
            .data_directory(app.state::<Storage>().webview.clone())
            .disable_drag_drop_handler()
            .initialization_script(format!("window.tideViewer={init};"))
            .on_navigation(|url| {
                url.host_str() == Some("tauri.localhost") && url.path() == "/"
                    || url.host_str() == Some("tauri.localhost") && url.path() == "/index.html"
            })
            .build();
    if let Err(e) = built {
        views.0.lock().unwrap().remove(&id);
        return Err(format!("无法创建预览窗口：{e}"));
    }
    Ok(())
}
#[tauri::command]
pub async fn viewer_read(window: WebviewWindow) -> Result<View> {
    let entry = target(&window)?;
    tauri::async_runtime::spawn_blocking(move || entry.read())
        .await
        .map_err(|_| "读取预览失败。")?
}

// No localhost listener. WebView2 intercepts only this window's private
// resource origin. A snippet has no project directory at all.
fn asset(path: &str, scripts: bool) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "css" => Some("text/css; charset=utf-8"),
        "js" | "mjs" if scripts => Some("text/javascript; charset=utf-8"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        "woff" => Some("font/woff"),
        "woff2" => Some("font/woff2"),
        "ttf" => Some("font/ttf"),
        _ => None,
    }
}
fn serve(
    entry: &Target,
    path: &str,
    origin: &str,
    scripts: bool,
) -> Result<Response<Cow<'static, [u8]>>> {
    let path = percent_decode_str(path.strip_prefix('/').ok_or("路径无效")?)
        .decode_utf8()
        .map_err(|_| "路径无效")?;
    if !path.split('/').all(project_files::allowed) {
        return Err("路径无效".into());
    }
    let (mime, bytes) = if entry.local_path() == Some(path.as_ref()) {
        let View::Text {
            data,
            clipped: false,
        } = entry.read()?
        else {
            return Err("HTML 过大或编码不支持".into());
        };
        ("text/html; charset=utf-8", data.into_bytes())
    } else {
        let Target::File { project, .. } = entry else {
            return Err("代码块不读取本机资源".into());
        };
        let mime = asset(&path, scripts).ok_or("资源格式不支持")?;
        (
            mime,
            project_files::resource(project, &path, 5 * 1024 * 1024)?,
        )
    };
    let (sandbox, js) = if scripts {
        ("allow-scripts", format!("'unsafe-inline' {origin}"))
    } else {
        ("", "'none'".into())
    };
    let policy = format!(
        "sandbox {sandbox}; default-src 'none'; base-uri 'none'; form-action 'none'; frame-src 'none'; worker-src 'none'; style-src 'unsafe-inline' {origin}; img-src data: {origin}; font-src data: {origin}; script-src {js}"
    );
    Response::builder()
        .header("Content-Type", mime)
        .header("Content-Security-Policy", policy)
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .header("X-Content-Type-Options", "nosniff")
        .header("Access-Control-Allow-Origin", "null")
        .body(Cow::Owned(bytes))
        .map_err(|e| e.to_string())
}
struct Surface {
    web: WebView,
    loading: Rc<Cell<bool>>,
    scripts: bool,
}
thread_local! {
    static PAGES:RefCell<HashMap<String,Surface>>=RefCell::new(HashMap::new());
}

pub fn destroy(app: &AppHandle, label: &str) {
    app.state::<Viewers>().0.lock().unwrap().remove(label);
    let id = label.to_string();
    let _ = app.run_on_main_thread(move || {
        PAGES.with(|pages| {
            pages.borrow_mut().remove(&id);
        });
    });
}
#[derive(Deserialize)]
pub struct BoxSize {
    top: u32,
    width: u32,
    height: u32,
}
impl BoxSize {
    fn rect(&self) -> Rect {
        Rect {
            position: PhysicalPosition::new(0, self.top.clamp(24, 1000) as i32).into(),
            size: PhysicalSize::new(self.width.clamp(1, 32768), self.height.clamp(1, 32768)).into(),
        }
    }
}
fn create(
    window: &WebviewWindow,
    entry: Arc<Target>,
    bounds: Rect,
    scripts: bool,
    url: &str,
) -> Result<Surface> {
    let remote = matches!(&*entry, Target::Web { .. });
    let profile = window.state::<Storage>().webview.with_file_name(if remote {
        "browser"
    } else {
        "preview"
    });
    let mut context = WebContext::new(Some(profile));
    let loading = Rc::new(Cell::new(true));
    let busy = loading.clone();
    let mut builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_bounds(bounds)
        .with_incognito(true)
        .with_focused(false)
        .with_additional_browser_args("--autoplay-policy=user-gesture-required")
        .with_general_autofill_enabled(false)
        .with_devtools(false)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_on_page_load_handler(move |event, _| {
            busy.set(matches!(event, wry::PageLoadEvent::Started))
        });
    if remote {
        builder = builder
            .with_url(address(url)?)
            .with_navigation_handler(|url| address(&url).is_ok());
    } else {
        let path = entry.local_path().ok_or("不是 HTML 文件")?;
        let scheme = format!("tide{}", uuid::Uuid::new_v4().simple());
        let origin = format!("http://{scheme}.localhost");
        let mut page = Url::parse(&origin).map_err(|_| "页面地址无效")?;
        page.path_segments_mut()
            .map_err(|_| "路径无效")?
            .extend(path.split('/'));
        let start = page.to_string();
        builder = builder
            .with_custom_protocol(scheme, move |_, req| {
                let result = if req.method() == "GET"
                    && req
                        .uri()
                        .authority()
                        .is_some_and(|a| a.as_str() == "localhost")
                {
                    serve(&entry, req.uri().path(), &origin, scripts)
                } else {
                    Err("请求不支持".into())
                };
                result.unwrap_or_else(|_| {
                    Response::builder()
                        .status(403)
                        .body(Cow::Owned(vec![]))
                        .unwrap()
                })
            })
            .with_url(&start)
            .with_navigation_handler(move |s| s.split('#').next() == Some(start.as_str()));
    }
    let web = builder
        .build_as_child(window)
        .map_err(|e| format!("WebView2 无法打开预览：{e}"))?;
    Ok(Surface {
        web,
        loading,
        scripts,
    })
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Control {
    Show {
        bounds: BoxSize,
        url: String,
        scripts: bool,
    },
    Bounds {
        bounds: BoxSize,
    },
    Hide,
    Back,
    Forward,
    Reload,
    Status,
    Zoom {
        factor: f64,
    },
}
#[derive(Serialize, Default)]
pub struct Status {
    url: String,
    back: bool,
    forward: bool,
    loading: bool,
}
fn control(window: &WebviewWindow, entry: Arc<Target>, action: Control) -> Result<Status> {
    let id = window.label();
    let remote = matches!(&*entry, Target::Web { .. });
    if let Control::Show {
        bounds,
        url,
        scripts,
    } = &action
    {
        let build = PAGES.with(|p| p.borrow().get(id).is_none_or(|s| s.scripts != *scripts));
        if build {
            let surface = create(window, entry, bounds.rect(), *scripts, url)?;
            if target(window).is_err() {
                return Err("窗口已关闭".into());
            }
            let old = PAGES.with(|p| p.borrow_mut().insert(id.into(), surface));
            drop(old);
        } else {
            PAGES.with(|pages| -> Result<()> {
                let map = pages.borrow();
                let web = &map.get(id).ok_or("窗口已关闭")?.web;
                web.set_bounds(bounds.rect()).map_err(|e| e.to_string())?;
                if remote {
                    web.load_url(&address(url)?).map_err(|e| e.to_string())?
                } else {
                    web.reload().map_err(|e| e.to_string())?
                }
                web.set_visible(true).map_err(|e| e.to_string())
            })?;
        }
    }
    PAGES.with(|pages| {
        let map = pages.borrow();
        let Some(s) = map.get(id) else {
            return Ok(Status::default());
        };
        let w = &s.web;
        match action {
            Control::Bounds { bounds } => w.set_bounds(bounds.rect()),
            Control::Hide => w.set_visible(false),
            Control::Back if remote => w.go_back(),
            Control::Forward if remote => w.go_forward(),
            Control::Reload => w.reload(),
            Control::Zoom { factor } => w.zoom(factor.clamp(0.4, 3.)),
            _ => Ok(()),
        }
        .map_err(|e| e.to_string())?;
        let url = if remote {
            w.url()
                .ok()
                .and_then(|s| address(&s).ok())
                .unwrap_or_default()
        } else {
            String::new()
        };
        Ok(Status {
            url,
            back: w.can_go_back().unwrap_or(false),
            forward: w.can_go_forward().unwrap_or(false),
            loading: s.loading.get(),
        })
    })
}

#[tauri::command]
pub async fn viewer_control(window: WebviewWindow, action: Control) -> Result<Status> {
    let entry = target(&window)?;
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let w = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = tx.try_send(control(&w, entry, action));
        })
        .map_err(|e| e.to_string())?;
    rx.recv().await.ok_or("浏览器未响应。")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_allows_web_and_dev_servers_but_not_native_or_ipc() {
        for s in [
            "https://example.org/a?q=1",
            "http://127.0.0.1:5173/",
            "http://localhost:3000",
            "http://[::1]:8080",
        ] {
            assert!(address(s).is_ok(), "{s}");
        }
        for s in [
            "file:///C:/notes",
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://ipc.localhost/test",
            "http://TAURI.localhost./",
            "tauri://localhost/",
            "https://user:password@example.org",
            "https://x\\a",
            "",
        ] {
            assert!(address(s).is_err(), "{s}");
        }
    }
    #[test]
    fn snippets_have_no_files_and_scripts_are_explicit() {
        let code = Target::Html {
            text: "<h1>Hello</h1>".into(),
        };
        let origin = "http://tidesample.localhost";
        let page = serve(&code, "/index.html", origin, false).unwrap();
        assert!(
            page.headers()["Content-Security-Policy"]
                .to_str()
                .unwrap()
                .contains("script-src 'none'")
        );
        assert!(serve(&code, "/theme.css", origin, true).is_err());
        assert!(
            serve(&code, "/index.html", origin, true).unwrap().headers()["Content-Security-Policy"]
                .to_str()
                .unwrap()
                .contains("sandbox allow-scripts")
        );
    }
    #[test]
    fn project_preview_limits_resources_and_checks_pdf_signature() {
        let root = std::env::temp_dir().join(format!("tide-viewer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("dir")).unwrap();
        let root = dunce::canonicalize(root).unwrap();
        for (path, text) in [
            ("dir/a b.html", "<link href='theme.css'>"),
            ("dir/theme.css", "h1{color:red}"),
            ("dir/app.js", "{}"),
            ("dir/.env.js", "{}"),
            ("dir/pass.txt", "no"),
            ("doc.pdf", "%PDF-1.4"),
            ("bad.pdf", "wrong"),
        ] {
            std::fs::write(root.join(path), text).unwrap();
        }
        let entry = Target::File {
            project: root.clone(),
            relative: "dir/a b.html".into(),
        };
        let request = |path, js| serve(&entry, path, "http://tide123.localhost", js);
        assert!(request("/dir/a%20b.html", false).is_ok());
        assert!(request("/dir/theme.css", false).is_ok());
        assert!(request("/dir/app.js", false).is_err());
        assert!(request("/dir/app.js", true).is_ok());
        for path in [
            "/dir/%2eenv.js",
            "/dir/pass.txt",
            "/dir/../dir/theme.css",
            "/dir/%2e%2e/dir/theme.css",
            "/dir/C:%5Ctest.css",
            "//dir/app.js",
        ] {
            assert!(request(path, true).is_err(), "{path}");
        }
        assert!(matches!(
            project_files::preview(&root, "doc.pdf"),
            Ok(View::Pdf { .. })
        ));
        assert!(project_files::preview(&root, "bad.pdf").is_err());
        std::fs::hard_link(root.join("dir/app.js"), root.join("other.js")).unwrap();
        assert!(request("/other.js", true).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
