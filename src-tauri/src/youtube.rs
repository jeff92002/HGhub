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
    plugin_id: Option<String>,
) -> Result<(), String> {
    if window.label() != "main" || video_id.as_deref().is_some_and(|id| !valid_id(id)) {
        return Err("無效的 YouTube 播放要求".into());
    }
    #[cfg(target_os = "windows")]
    {
        use tauri::Manager;
        let host = window.state::<crate::plugins::PluginHost>();
        let manager = host.manager(window.app_handle()).await.map_err(|e| e.message)?;
        let owner = match plugin_id {
            Some(id) if video_id.is_some() => { let meta=manager.meta(&id).await.map_err(|e|e.message)?; (meta.id, meta.name) }
            _ => ("@host.youtube".to_string(), "YouTube 播放器".to_string()),
        };
        let guard = manager.domain_guard.clone();
        let app_window = window.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = tx.send(windows::update(&app_window, video_id, bounds, guard, owner));
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (bounds,plugin_id);
        Err("此播放器適用於 Windows".into())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::Bounds;
    use std::{borrow::Cow, cell::RefCell};
    use tauri::Manager;
    use wry::{
        dpi::{PhysicalPosition, PhysicalSize},
        http::Response,
        NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
        WebViewExtWindows,
    };

    thread_local! {
        static PLAYER: RefCell<Option<((String,String), WebView)>> = const { RefCell::new(None) };
    }

    pub(super) fn update(
        window: &tauri::WebviewWindow,
        id: Option<String>,
        bounds: Option<Bounds>,
        guard: std::sync::Arc<hghub_hpp::domain_guard::DomainGuard>,
        owner: (String,String),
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
                if current.0 == id && current.1 == owner.0 {
                    return view.set_bounds(rect).map_err(|e| e.to_string());
                }
            }
            slot.replace(None);
            // Serve a tiny local parent page under the app's own identifier. This lets
            // WebView2 supply the iframe's referrer, including document.referrer.
            let app_config = window.config();
            let identity = &app_config.identifier;
            let (scheme, host) = identity.split_once('.').ok_or("應用識別碼無效")?;
            let url = format!("https://{identity}/player");
            let destination = url.clone();
            let route = format!("{scheme}://{host}/player");
            let html = format!(
                r#"<!doctype html><html lang="zh-Hant"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>YouTube</title><style>html,body,iframe{{width:100%;height:100%;margin:0;border:0;background:#000;display:block}}</style>
<iframe title="YouTube" src="https://www.youtube-nocookie.com/embed/{id}?playsinline=1&amp;origin=https%3A%2F%2F{identity}" referrerpolicy="strict-origin-when-cross-origin" allow="autoplay; encrypted-media; fullscreen; picture-in-picture" allowfullscreen></iframe></html>"#
            );
            let profile = window
                .path()
                .app_cache_dir()
                .map_err(|e| e.to_string())?
                .join("youtube-webview");
            let mut context = WebContext::new(Some(profile));
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_https_scheme(true)
                .with_custom_protocol(scheme.to_owned(), move |_, request| {
                    let response = Response::builder();
                    if request.method() != "GET" || request.uri().to_string() != route {
                        return response.status(404).body(Cow::Borrowed(&[][..])).unwrap();
                    }
                    response
                        .header("Content-Type", "text/html; charset=utf-8")
                        .header("Referrer-Policy", "strict-origin-when-cross-origin")
                        .header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; frame-src https://www.youtube-nocookie.com; base-uri 'none'")
                        .body(Cow::Owned(html.as_bytes().to_vec()))
                        .unwrap()
                })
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
            let provider = owner.0.clone();
            crate::windows_domain_filter::install(&view, guard, owner, "YouTube 播放器", Some(url.clone())).map_err(|e|e.to_string())?;
            view.load_url(&url).map_err(|e| e.to_string())?;
            slot.replace(Some(((id,provider), view)));
            Ok(())
        })
    }
}
