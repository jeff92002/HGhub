use serde_json::{json, Value};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

#[cfg(target_os = "android")]
pub struct OrientationPlugin(pub tauri::plugin::PluginHandle<tauri::Wry>);

#[cfg(target_os = "android")]
#[tauri::command]
pub async fn set_orientation(landscape: bool, plugin: tauri::State<'_, OrientationPlugin>) -> Result<(), String> {
    plugin.0.run_mobile_plugin_async::<()>("setOrientation", serde_json::json!({"landscape": landscape})).await
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
pub fn set_orientation(landscape: bool) -> Result<(), String> {
    let _ = landscape;
    Err("當前平台不支持原生螢幕方向切換".into())
}

#[tauri::command]
pub fn app_boot() -> Value {
    json!({"strict_security":crate::network_policy::strict_security()})
}
#[tauri::command]
pub fn security_set(strict: bool) -> Result<bool, String> {
    crate::network_policy::set_strict_security(strict)?;
    Ok(crate::network_policy::strict_security())
}
#[tauri::command]
pub fn debug_log(app: tauri::AppHandle, msg: String) -> Result<(), String> {
    crate::logging::append_debug(&app.path().app_data_dir().map_err(|e| e.to_string())?, &msg)
}
#[tauri::command]
pub async fn open_url(app: tauri::AppHandle, url: String, plugin_id: Option<String>) -> Result<(), String> {
    let target = crate::network_policy::parse_target(&url)?;
    if let Some(id) = plugin_id { check_handoff(&app, &id, target.scheme(), target.host_str()).await?; }
    app.opener()
        .open_url(target.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_external_media(app: tauri::AppHandle, url: String, plugin_id: String) -> Result<(), String> {
    let target = hghub_hpp::model::external_url(&url).map_err(|e| e.message)?;
    check_handoff(&app, &plugin_id, &target.scheme, target.host.as_deref()).await?;
    app.opener().open_url(target.canonical, None::<&str>).map_err(|e| e.to_string())
}

async fn check_handoff(app: &tauri::AppHandle, id: &str, scheme: &str, hostname: Option<&str>) -> Result<(),String> {
    let host = app.state::<crate::plugins::PluginHost>();
    let manager = host.manager(app).await.map_err(|e| e.message)?;
    let meta = manager.meta(id).await.map_err(|e|e.message)?;
    if matches!(scheme, "http" | "https") {
        manager.domain_guard.authorize(&meta.id,&meta.name,hostname.ok_or("缺少域名")?,"交給外部應用").map_err(|e|e.message)?;
    }
    Ok(())
}
