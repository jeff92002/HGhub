use hghub_hpp::{library::Library, model, PluginManager};
use serde_json::json;

#[test]
fn selected_history_removal_preserves_other_sources_and_favorites() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let library = Library::open(path.clone()).unwrap();
    for plugin in ["a", "b"] {
        library.operation("put", &json!({"pluginId":plugin,"item":{"id":"same","title":plugin},"favorite":true,"tracking":true})).unwrap();
        for playlist in [None, Some("p1"), Some("p2")] {
            let mut progress = json!({"pluginId":plugin,"mediaId":"same","episodeId":"episode","positionSec":42});
            if let Some(id) = playlist { progress["playlistId"] = json!(id); }
            library.operation("progress.set", &progress).unwrap();
        }
    }
    library.operation("sources.link", &json!({"from":{"pluginId":"a","item":{"id":"same","title":"a"}},"to":{"pluginId":"b","item":{"id":"same","title":"b"}}})).unwrap();
    let before = std::fs::read(&path).unwrap();
    for items in [json!([]), json!([{"pluginId":"a","mediaId":"same"},{"pluginId":"b","mediaId":""}]), json!([{"pluginId":"a"}]), json!(vec![json!({"pluginId":"a","mediaId":"same"});501])] {
        assert!(library.operation("history.remove", &json!({"items":items})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    library.operation("history.remove", &json!({"items":[{"pluginId":"a","mediaId":"same"}]})).unwrap();
    drop(library);
    let library = Library::open(path).unwrap();
    for plugin in ["a", "b"] {
        let entry = library.operation("get", &json!({"pluginId":plugin,"mediaId":"same"})).unwrap();
        assert_eq!(entry["favorite"], true);
        assert_eq!(entry["tracking"], true);
        assert_eq!(entry.get("lastProgress").is_some(), plugin == "b");
        for playlist in [None, Some("p1"), Some("p2")] {
            let mut params = json!({"pluginId":plugin,"mediaId":"same","episodeId":"episode"});
            if let Some(id) = playlist { params["playlistId"] = json!(id); }
            assert_eq!(library.operation("progress.get", &params).unwrap().is_null(), plugin == "a");
        }
    }
    assert_eq!(library.operation("sources.get", &json!({"pluginId":"a","mediaId":"same"})).unwrap()[0]["pluginId"], "b");
}

#[test]
fn library_keys_progress_and_installation_lifetimes_are_independent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let library = Library::open(path.clone()).unwrap();
    for plugin in ["a", "b"] {
        library.operation("put", &json!({"pluginId":plugin,"item":{"id":"same","title":plugin},"favorite":true,"tracking":true})).unwrap();
    }
    for (playlist, episode, position) in [
        ("p1", "real-ep", 42),
        ("p2", "real-ep", 12),
        ("p1", "other-ep", 5),
    ] {
        library.operation("progress.set", &json!({"pluginId":"a","mediaId":"same","playlistId":playlist,"episodeId":episode,"positionSec":position})).unwrap();
    }
    library
        .operation(
            "put",
            &json!({"pluginId":"a","item":{"id":"same","title":"refreshed"}}),
        )
        .unwrap();
    assert_eq!(
        library
            .operation("get", &json!({"pluginId":"a","mediaId":"same"}))
            .unwrap()["favorite"],
        true
    );
    assert_eq!(
        library
            .operation("get", &json!({"pluginId":"b","mediaId":"same"}))
            .unwrap()["lastProgress"],
        serde_json::Value::Null
    );
    drop(library);
    let library = Library::open(path).unwrap();
    assert_eq!(
        library
            .operation(
                "progress.get",
                &json!({"pluginId":"a","mediaId":"same","playlistId":"p1","episodeId":"real-ep"})
            )
            .unwrap()["positionSec"],
        42
    );
    library.operation("history.clear", &json!({})).unwrap();
    let entries = library.operation("list", &json!({})).unwrap();
    assert!(entries
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["favorite"] == true && e.get("lastProgress").is_none()));
    assert_eq!(
        library
            .operation(
                "progress.get",
                &json!({"pluginId":"a","mediaId":"same","playlistId":"p1","episodeId":"real-ep"})
            )
            .unwrap(),
        serde_json::Value::Null
    );
}

#[test]
fn direct_feed_progress_has_no_playlist_and_never_collides_with_playlist_progress() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let library = Library::open(path.clone()).unwrap();
    library
        .operation(
            "put",
            &json!({"pluginId":"feed","item":{"id":"one","title":"One"}}),
        )
        .unwrap();
    let direct = json!({"pluginId":"feed","mediaId":"one","episodeId":"real","positionSec":7});
    library.operation("progress.set", &direct).unwrap();
    let playlist = json!({"pluginId":"feed","mediaId":"one","playlistId":"main","episodeId":"real","positionSec":12});
    library.operation("progress.set", &playlist).unwrap();
    assert_eq!(
        library.operation("progress.get", &direct).unwrap()["positionSec"],
        7
    );
    assert_eq!(
        library.operation("progress.get", &playlist).unwrap()["positionSec"],
        12
    );
    assert!(library
        .operation("progress.get", &direct)
        .unwrap()
        .get("playlistId")
        .is_none());
    assert!(library.operation("progress.set", &json!({"pluginId":"feed","mediaId":"one","playlistId":"","episodeId":"real","positionSec":99})).is_err());
    drop(library);
    let library = Library::open(path).unwrap();
    assert_eq!(
        library.operation("progress.get", &direct).unwrap()["positionSec"],
        7
    );
    assert_eq!(
        library.operation("progress.get", &playlist).unwrap()["positionSec"],
        12
    );
}

#[test]
fn confirmed_sources_merge_associations_without_moving_favorites_or_progress() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let library = Library::open(path.clone()).unwrap();
    for plugin in ["a", "b", "c", "d"] {
        library.operation("put", &json!({"pluginId":plugin,"item":{"id":"same","title":plugin},"favorite":plugin=="a","tracking":plugin=="c"})).unwrap();
        library.operation("progress.set", &json!({"pluginId":plugin,"mediaId":"same","playlistId":"main","episodeId":"actual","positionSec":if plugin=="a"{23}else{7}})).unwrap();
    }
    let link = |from, to| json!({"from":{"pluginId":from,"item":{"id":"same","title":from}},"to":{"pluginId":to,"item":{"id":"same","title":to}}});
    library.operation("sources.link", &link("a", "b")).unwrap();
    library.operation("sources.link", &link("c", "d")).unwrap();
    library.operation("sources.link", &link("b", "c")).unwrap();
    library.operation("sources.link", &link("a", "b")).unwrap();
    for plugin in ["a", "b", "c", "d"] {
        let sources = library
            .operation("sources.get", &json!({"pluginId":plugin,"mediaId":"same"}))
            .unwrap();
        assert_eq!(sources.as_array().unwrap().len(), 3);
        assert!(sources
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["pluginId"] != plugin));
        let entry = library
            .operation("get", &json!({"pluginId":plugin,"mediaId":"same"}))
            .unwrap();
        assert_eq!(entry["favorite"], plugin == "a");
        assert_eq!(entry["tracking"], plugin == "c");
        assert_eq!(
            entry["lastProgress"]["positionSec"],
            if plugin == "a" { 23 } else { 7 }
        );
    }
    drop(library);
    let library = Library::open(path.clone()).unwrap();
    assert_eq!(
        library
            .operation("sources.get", &json!({"pluginId":"a","mediaId":"same"}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let before = std::fs::read(path.clone()).unwrap();
    for invalid in [
        link("a", "a"),
        json!({"from":{"pluginId":"new","item":{"id":"x","title":"valid"}},"to":{"pluginId":"other","item":{"id":"x"}}}),
    ] {
        assert!(library.operation("sources.link", &invalid).is_err());
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
    assert_eq!(
        library
            .operation("get", &json!({"pluginId":"new","mediaId":"x"}))
            .unwrap(),
        serde_json::Value::Null
    );
    library.operation("sources.link", &json!({"from":{"pluginId":"new","item":{"id":"x","title":"New"}},"to":{"pluginId":"a","item":{"id":"same","title":"A"}}})).unwrap();
    assert_eq!(
        library
            .operation("sources.get", &json!({"pluginId":"new","mediaId":"x"}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn rejected_library_writes_preserve_memory_and_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let lib = Library::open(path.clone()).unwrap();
    lib.operation(
        "put",
        &json!({"pluginId":"a","item":{"id":"one","title":"valid"},"favorite":true}),
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    for p in [
        json!({"pluginId":"a","item":{"id":"one","title":"changed"},"favorite":"bad"}),
        json!({"pluginId":"a","item":{"id":"one","title":{}}}),
    ] {
        assert!(lib.operation("put", &p).is_err());
    }
    assert!(lib.operation("progress.set",&json!({"pluginId":"a","mediaId":"one","playlistId":"main","episodeId":"ep","positionSec":-1})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        lib.operation("get", &json!({"pluginId":"a","mediaId":"one"}))
            .unwrap()["item"]["title"],
        "valid"
    );
}

#[test]
fn progress_can_create_and_refresh_its_item_in_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let lib = Library::open(path.clone()).unwrap();
    let mut args = json!({"pluginId":"a","mediaId":"one","episodeId":"first","positionSec":3,
                          "item":{"id":"one","title":"Film"}});
    let mut wrong = args.clone();
    wrong["item"]["id"] = json!("other");
    assert!(lib.operation("progress.set", &wrong).is_err());
    assert!(!path.exists(), "invalid first play must create neither item nor progress");
    lib.operation("progress.set", &args).unwrap();
    let entry = lib.operation("get", &args).unwrap();
    assert_eq!(entry["favorite"], false);
    assert_eq!(entry["item"]["title"], "Film");
    assert_eq!(entry["lastProgress"], lib.operation("progress.get", &args).unwrap());

    lib.operation("put", &json!({"pluginId":"a","item":args["item"],"favorite":true,"tracking":true})).unwrap();
    args["item"]["title"] = json!("Updated");
    args["positionSec"] = json!(6);
    lib.operation("progress.set", &args).unwrap();
    let before = std::fs::read(&path).unwrap();
    args["positionSec"] = json!(-1);
    args["item"]["title"] = json!("Rejected");
    assert!(lib.operation("progress.set", &args).is_err());
    assert_eq!(before, std::fs::read(&path).unwrap());
    let stored = Library::open(path).unwrap().operation("get", &args).unwrap();
    assert_eq!(stored["favorite"], true);
    assert_eq!(stored["tracking"], true);
    assert_eq!(stored["item"]["title"], "Updated");
    assert_eq!(stored["lastProgress"]["positionSec"], 6);
}

#[test]
fn detail_keeps_valid_playlists_and_isolates_bad_labels_or_cursors() {
    let long_label = "📺".repeat(202);
    let detail = model::validate_result("media.getDetail", json!({
        "id":"movie", "title":"Movie", "related":[{"id":"other","title":"More"}],
        "playlists":[
            {"id":"main","label":long_label,"next":null,"episodes":[{"id":"one","index":1}]},
            {"id":"broken-label","label":{"zh":"主線"},"episodes":[]},
            {"id":"broken-cursor","next":42,"episodes":[]},
            {"id":"dub","label":"配音","kind":"dub","next":"page-2","episodes":[]}
        ]
    }), false).unwrap();
    let lists = detail["playlists"].as_array().unwrap();
    assert_eq!(lists.len(), 2);
    assert_eq!(lists[0]["label"], "📺".repeat(200));
    assert_eq!(lists[0]["episodes"][0]["id"], "one");
    assert_eq!(lists[1]["next"], "page-2");
    assert_eq!(detail["related"][0]["title"], "More");
}

#[test]
fn structured_content_discards_bad_rows_and_unknown_fields() {
    let sections=model::validate_result("home.getSections",json!({"items":[{"id":"row","layout":"row","items":[{"id":"a","title":"Valid","year":2026,"unknown":true},{"id":"b","title":"Bad","year":{}}],"unknown":true},{"id":"bad","layout":"markup","items":[]}],"next":"cursor","unknown":true}),false).unwrap();
    assert_eq!(sections["items"].as_array().unwrap().len(), 1);
    assert_eq!(sections["items"][0]["items"].as_array().unwrap().len(), 1);
    assert!(sections.get("unknown").is_none());
    assert!(sections["items"][0].get("unknown").is_none());
    let cats=model::validate_result("catalog.getCategories",json!([{"id":"one","label":"One","children":[{"id":"two","label":"Two","children":[{"id":"three","label":"Three"}]}]},{"id":"good","label":"Good"}]),false).unwrap();
    assert_eq!(cats[0]["children"].as_array().unwrap().len(), 0);
    assert!(model::validate_result("search.getFilters", json!({}), false).is_err());
}

#[tokio::test]
async fn capability_discovery_and_removal_keep_local_library() {
    let dir = tempfile::tempdir().unwrap();
    let host = PluginManager::open(dir.path().into()).unwrap();
    let code = r#"export const meta={id:"fixture.content",name:"Content",version:"1.0.0",protocol:1};export default ()=>({media:{getDetail(){},resolvePlayback(){}},home:{getSections(){return {items:[]}}},catalog:{getCategories(){return []},list(){return {items:[]}}},search:{search(){return {items:[]}},getFilters(){return []}},library:{listMedia(){return {items:[]}}},updates:{check(){return []}}});"#;
    let first = host.import_code(code.into(), None, false).await.unwrap();
    assert_eq!(first.status, "ready");
    for method in [
        "home.getSections",
        "catalog.getCategories",
        "catalog.list",
        "search.getFilters",
        "library.listMedia",
        "updates.check",
    ] {
        assert!(first.methods.iter().any(|m| m == method));
    }
    host.library.operation("put",&json!({"pluginId":"fixture.content","item":{"id":"one","title":"One"},"favorite":true})).unwrap();
    let second = host.import_code(code.into(), None, false).await.unwrap();
    assert_ne!(first.revision, second.revision);
    host.remove("fixture.content").await.unwrap();
    assert_eq!(
        host.library
            .operation("list", &json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let bad = code.replace(
        "getCategories(){return []},list(){return {items:[]}}",
        "getCategories(){return []}",
    );
    assert_eq!(
        host.import_code(bad, None, false).await.unwrap().status,
        "failed"
    );
}

#[test]
fn checkpoints_keep_old_libraries_small_and_cannot_restore_deleted_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.json");
    let mut entries = serde_json::Map::new();
    for n in 0..100 {
        let id = n.to_string();
        let key = serde_json::to_string(&["a", &id]).unwrap();
        entries.insert(key, json!({"pluginId":"a","mediaId":id,"item":{"id":id,"title":"Film"},"favorite":true,"tracking":false,"updatedAt":1}));
    }
    let legacy = serde_json::to_vec(&json!({"entries":entries,"progress":{}})).unwrap();
    std::fs::write(&path,&legacy).unwrap();
    let library = Library::open(path.clone()).unwrap();
    let mut args = json!({"pluginId":"a","mediaId":"8","playlistId":"a","episodeId":"1","positionSec":5});
    for (episode, seconds) in [("1",5),("2",17),("1",8)] {
        args["episodeId"] = json!(episode);
        args["positionSec"] = json!(seconds);
        library.operation("progress.set",&args).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), legacy);
    let directory = dir.path().join(".library-progress").join("0");
    let records: Vec<_> = std::fs::read_dir(&directory).unwrap().map(|r| {
        let file = r.unwrap().path();
        (file.file_name().unwrap().to_owned(), std::fs::read(file).unwrap())
    }).collect();
    assert_eq!(records.len(),2);
    let size = records.iter().map(|r|r.1.len()).max().unwrap();
    assert!(size * 10 < legacy.len());
    println!("100 favorites: legacy snapshot {} bytes, largest episode checkpoint {} bytes",legacy.len(),size);
    drop(library);
    let reopened = Library::open(path.clone()).unwrap();
    assert_eq!(reopened.operation("get",&args).unwrap()["lastProgress"]["positionSec"],8);
    args["episodeId"]=json!("2");
    assert_eq!(reopened.operation("progress.get",&args).unwrap()["positionSec"],17);
    reopened.operation("history.clear",&json!({})).unwrap();
    drop(reopened);
    // Simulate a process dying after committing the clear and before directory cleanup.
    std::fs::create_dir_all(&directory).unwrap();
    for (name, bytes) in records {std::fs::write(directory.join(name),bytes).unwrap();}
    let reopened = Library::open(path).unwrap();
    assert!(reopened.operation("progress.get",&args).unwrap().is_null());
    assert_eq!(reopened.operation("get",&args).unwrap()["favorite"],true);
}
