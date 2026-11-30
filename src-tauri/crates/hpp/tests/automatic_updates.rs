use hghub_hpp::PluginManager;
use serde_json::json;
use std::sync::Arc;

const PLUGIN: &str = r#"export const meta={id:FIXTURE_ID,name:FIXTURE_NAME,version:FIXTURE_VERSION,protocol:1,allowInsecureHttp:true,updateUrl:UPDATE_URL};
export default ()=>({media:{getDetail({id}){return {id,title:id,playlists:[{id:'main',episodes:[]}]};},resolvePlayback(){return {streams:[{url:'http://media.example/video.mp4',format:'progressive'}]};}}});"#;

fn plugin(id: &str, name: &str, version: &str, update_url: &str) -> String {
    PLUGIN
        .replace("FIXTURE_ID", &serde_json::to_string(id).unwrap())
        .replace("FIXTURE_NAME", &serde_json::to_string(name).unwrap())
        .replace("FIXTURE_VERSION", &serde_json::to_string(version).unwrap())
        .replace("UPDATE_URL", &serde_json::to_string(update_url).unwrap())
}

#[tokio::test]
async fn startup_check_queues_by_policy_defers_during_playback_and_installs_when_idle() {
    let root = tempfile::tempdir().unwrap();
    let update = root.path().join("update.js");
    let update = update.to_string_lossy().into_owned();
    std::fs::write(
        &update,
        plugin(
            "fixture.automatic",
            "自动更新虚构源",
            "1.1.0",
            &update,
        ),
    )
    .unwrap();
    let manager = Arc::new(PluginManager::with_mode(root.path().into(), Some(false)).unwrap());
    let original = plugin(
        "fixture.automatic",
        "自动更新虚构源",
        "1.0.0",
        &update,
    );
    assert_eq!(
        manager
            .import_code(original, None, false)
            .await
            .unwrap()
            .status,
        "ready"
    );
    manager
        .update_policy_set(hghub_hpp::manager::UpdatePolicy {
            check_on_startup: true,
            auto_install: true,
        })
        .unwrap();
    let active = manager
        .prepare_media(
            "fixture.automatic",
            json!({"mediaId":"one","episodeId":"real","reason":"play","codecs":["h264"]}),
            0,
            None,
            "playback".into(),
        )
        .await
        .unwrap();
    let state = manager.startup_updates("startup").await.unwrap();
    assert_eq!(manager.list().await[0].meta.version, "1.0.0");
    assert_eq!(
        state
            .items
            .iter()
            .find(|v| v.id == "fixture.automatic")
            .unwrap()
            .status,
        "deferred"
    );
    manager.sessions.release(&active.session_id);
    let installed = manager
        .apply_pending_updates(None, "idle", true)
        .await
        .unwrap();
    assert!(installed.changed);
    assert_eq!(manager.list().await[0].meta.version, "1.1.0");
    assert_eq!(
        installed
            .items
            .iter()
            .find(|v| v.id == "fixture.automatic")
            .unwrap()
            .status,
        "installed"
    );
    assert_eq!(
        manager
            .check_updates(vec!["fixture.automatic".into()], "manual-a")
            .await
            .unwrap()
            .statuses[0]
            .status,
        "current"
    );
    std::fs::write(
        &update,
        plugin(
            "fixture.automatic",
            "自动更新虚构源",
            "1.2.0",
            &update,
        ),
    )
    .unwrap();
    assert_eq!(
        manager
            .check_updates(vec!["fixture.automatic".into()], "manual-b")
            .await
            .unwrap()
            .statuses[0]
            .status,
        "available"
    );
}

#[tokio::test]
async fn startup_policy_off_skips_network_and_automatic_install_off_keeps_updates_available() {
    let dir = tempfile::tempdir().unwrap();
    let update = dir.path().join("update.js");
    let update = update.to_string_lossy().into_owned();
    let manager = Arc::new(PluginManager::with_mode(dir.path().into(), Some(false)).unwrap());
    let original = plugin("fixture.off", "关闭的虚构更新", "1.0.0", &update);
    manager.import_code(original, None, false).await.unwrap();
    let state = manager.startup_updates("disabled-startup").await.unwrap();
    assert!(state.items.is_empty());
    std::fs::write(
        &update,
        plugin("fixture.off", "关闭的虚构更新", "1.1.0", &update),
    )
    .unwrap();
    manager
        .update_policy_set(hghub_hpp::manager::UpdatePolicy {
            check_on_startup: false,
            auto_install: false,
        })
        .unwrap();
    let check = manager
        .check_updates(vec!["fixture.off".into()], "manual")
        .await
        .unwrap();
    assert_eq!(check.statuses[0].status, "available");
    let state = manager
        .apply_pending_updates(None, "no-auto-install", true)
        .await
        .unwrap();
    assert!(!state.changed);
    assert_eq!(manager.list().await[0].meta.version, "1.0.0");
    assert_eq!(state.items[0].status, "available");
}

#[tokio::test]
async fn remove_and_reimport_revoke_downloaded_update_state() {
    let dir = tempfile::tempdir().unwrap();
    let update = dir.path().join("update.js");
    let url = update.to_str().unwrap();
    std::fs::write(&update, plugin("fixture.revoked", "Update fixture", "1.1.0", url)).unwrap();
    let original = plugin("fixture.revoked", "Update fixture", "1.0.0", url);
    let queue = dir.path().join(".updates/fixture.revoked.json");
    let manager = PluginManager::with_mode(dir.path().into(), Some(false)).unwrap();
    manager
        .import_code(original.clone(), None, false)
        .await
        .unwrap();
    manager
        .check_updates(vec!["fixture.revoked".into()], "before-reimport")
        .await
        .unwrap();
    assert!(queue.exists());
    assert_eq!(manager.update_state().items.len(), 1);

    manager
        .import_code(original.clone(), None, false)
        .await
        .unwrap();
    assert!(!queue.exists());
    assert!(manager.update_state().items.is_empty());

    manager
        .check_updates(vec!["fixture.revoked".into()], "before-remove")
        .await
        .unwrap();
    assert!(queue.exists());
    let stale_notice = std::fs::read(dir.path().join("updates.json")).unwrap();
    let stale_queue = std::fs::read(&queue).unwrap();
    manager.remove("fixture.revoked").await.unwrap();
    assert!(!queue.exists());
    assert!(manager.update_state().items.is_empty());
    manager.import_code(original, None, false).await.unwrap();
    drop(manager);

    std::fs::write(dir.path().join("updates.json"), stale_notice).unwrap();
    std::fs::write(&queue, stale_queue).unwrap();

    let manager = PluginManager::with_mode(dir.path().into(), Some(false)).unwrap();
    let state = manager
        .apply_pending_updates(None, "after-reinstall", false)
        .await
        .unwrap();
    assert!(!state.changed);
    assert_eq!(state.items[0].status, "failed");
    assert!(state.items[0]
        .error
        .as_ref()
        .unwrap()
        .message
        .contains("重新检查"));
    assert!(!queue.exists());
    assert_eq!(manager.list().await[0].meta.version, "1.0.0");

}

#[tokio::test]
async fn downloaded_update_survives_restart_for_same_installation() {
    let dir = tempfile::tempdir().unwrap();
    let update = dir.path().join("update.js");
    let url = update.to_str().unwrap();
    std::fs::write(&update, plugin("fixture.restart", "Update fixture", "1.1.0", url)).unwrap();
    let original = plugin("fixture.restart", "Update fixture", "1.0.0", url);
    let manager = PluginManager::with_mode(dir.path().into(), Some(false)).unwrap();
    manager.import_code(original, None, false).await.unwrap();
    manager
        .check_updates(vec!["fixture.restart".into()], "before-restart")
        .await
        .unwrap();
    drop(manager);

    let manager = PluginManager::with_mode(dir.path().into(), Some(false)).unwrap();
    let state = manager
        .apply_pending_updates(None, "after-restart", false)
        .await
        .unwrap();
    assert!(state.changed);
    assert_eq!(manager.list().await[0].meta.version, "1.1.0");
    assert_eq!(state.items[0].status, "installed");

}
