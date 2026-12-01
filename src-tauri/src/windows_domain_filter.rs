// Install before loading the remote page, including its frames and workers.
use hghub_hpp::domain_guard::DomainGuard;
use std::sync::Arc;
use webview2_com::{
    take_pwstr,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_22, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
    },
    NavigationStartingEventHandler, WebResourceRequestedEventHandler,
};
use windows::core::{w, Interface, BOOL, PWSTR};
use wry::{WebView, WebViewExtWindows};

pub fn install(
    view: &WebView,
    guard: Arc<DomainGuard>,
    owner: (String, String),
    purpose: &'static str,
    local_page: Option<String>,
) -> windows::core::Result<()> {
    unsafe {
        let core = view.controller().CoreWebView2()?;
        let env = view.environment();
        // The all-source filter includes cross-origin frames and shared workers.
        // Fail closed if the runtime cannot provide it.
        core.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        let nav_guard = guard.clone();
        let nav_owner = owner.clone();
        let navigation = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut redirected = BOOL::default();
            args.IsRedirected(&mut redirected)?;
            if redirected.as_bool() {
                let mut raw = PWSTR::null();
                args.Uri(&mut raw)?;
                if let Ok(url) = tauri::Url::parse(&take_pwstr(raw)) {
                    if let Some(host) = url.host_str() {
                        if nav_guard.refuse_redirect(&nav_owner.0, &nav_owner.1, host) {
                            args.SetCancel(true)?;
                        }
                    }
                }
            }
            Ok(())
        }));
        core.add_NavigationStarting(&navigation, &mut 0)?;
        core.add_FrameNavigationStarting(&navigation, &mut 0)?;
        let denied = env.CreateWebResourceResponse(
            None,
            403,
            w!("Blocked by HGhub"),
            w!("Cache-Control: no-store"),
        )?;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut uri = PWSTR::null();
                let allowed = args.Request().and_then(|r| r.Uri(&mut uri)).is_ok() && {
                    let raw = take_pwstr(uri);
                    local_page.as_deref() == Some(raw.as_str())
                        || tauri::Url::parse(&raw).is_ok_and(|url| {
                            if matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
                                url.host_str().is_some_and(|host| {
                                    guard.authorize(&owner.0, &owner.1, host, purpose).is_ok()
                                })
                            } else {
                                matches!(url.scheme(), "data" | "blob" | "about")
                            }
                        })
                };
                if !allowed {
                    args.SetResponse(&denied)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}
