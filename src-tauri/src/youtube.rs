// This WebView2 child belongs to the HGhub window but has no Tauri IPC or plugin bridge.
#[derive(serde::Deserialize)]
pub struct Bounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn valid_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[tauri::command]
pub async fn set_youtube_player(
    window: tauri::WebviewWindow,
    video_id: Option<String>,
    bounds: Option<Bounds>,
) -> Result<(), String> {
    if window.label() != "main" || video_id.as_deref().is_some_and(|id| !valid_id(id)) {
        return Err("無效的 YouTube 播放要求".into());
    }
    #[cfg(target_os = "windows")]
    {
        let app_window = window.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = tx.send(windows::update(&app_window, video_id, bounds));
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = bounds;
        Err("此播放器適用於 Windows".into())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::Bounds;
    use std::cell::RefCell;
    use tauri::Manager;
    use wry::{
        dpi::{PhysicalPosition, PhysicalSize},
        http::{header::REFERER, HeaderMap},
        NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows,
    };

    thread_local! {
        static PLAYER: RefCell<Option<(String, WebView)>> = const { RefCell::new(None) };
    }

    pub(super) fn update(
        window: &tauri::WebviewWindow,
        id: Option<String>,
        bounds: Option<Bounds>,
    ) -> Result<(), String> {
        let Some(id) = id else {
            PLAYER.with(|player| player.replace(None));
            return Ok(());
        };
        let bounds = bounds.ok_or("缺少播放器位置")?;
        let rect = Rect {
            position: PhysicalPosition::new(bounds.x, bounds.y).into(),
            size: PhysicalSize::new(bounds.width, bounds.height).into(),
        };
        PLAYER.with(|slot| -> Result<(), String> {
            if let Some((current, view)) = slot.borrow().as_ref() {
                if current == &id {
                    return view.set_bounds(rect).map_err(|e| e.to_string());
                }
            }
            slot.replace(None);
            let url = format!("https://www.youtube-nocookie.com/embed/{id}?playsinline=1");
            let destination = url.clone();
            let profile = window
                .path()
                .app_cache_dir()
                .map_err(|e| e.to_string())?
                .join("youtube-webview");
            let mut context = WebContext::new(Some(profile));
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_bounds(rect)
                .with_incognito(true)
                .with_devtools(false)
                .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                .with_download_started_handler(|_, _| false)
                .with_navigation_handler(move |target| {
                    target == destination || target == "about:blank"
                })
                .build_as_child(window)
                .map_err(|e| e.to_string())?;
            unsafe {
                let settings = view
                    .controller()
                    .CoreWebView2()
                    .and_then(|core| core.Settings())
                    .map_err(|e| e.to_string())?;
                settings
                    .SetIsWebMessageEnabled(false)
                    .map_err(|e| e.to_string())?;
                settings
                    .SetAreHostObjectsAllowed(false)
                    .map_err(|e| e.to_string())?;
            }
            let mut headers = HeaderMap::new();
            let identity = format!("https://{}/", window.config().identifier);
            headers.insert(REFERER, identity.parse().map_err(|_| "應用識別碼無效")?);
            view.load_url_with_headers(&url, headers)
                .map_err(|e| e.to_string())?;
            slot.replace(Some((id, view)));
            Ok(())
        })
    }
}
