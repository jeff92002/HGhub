use super::*;

#[test]
fn host_operation_counts_are_bounded_and_reusable() {
    let mut budget = HostOperationBudget::default();
    for index in 0..MAX_HOST_OPERATIONS_PER_CALL {
        budget
            .reserve(&format!("call-{index}"), "scope", 1)
            .unwrap();
    }
    assert_eq!(
        budget.reserve("call-overflow", "scope", 1).unwrap_err().code,
        "RATE_LIMITED"
    );
    for index in 0..MAX_HOST_OPERATIONS_PER_CALL {
        budget.release(&format!("call-{index}"));
    }

    for index in 0..MAX_HOST_OPERATIONS_PER_PLUGIN {
        budget
            .reserve(
                &format!("plugin-{index}"),
                &format!("scope-{}", index / MAX_HOST_OPERATIONS_PER_CALL),
                1,
            )
            .unwrap();
    }
    assert_eq!(
        budget
            .reserve("plugin-overflow", "unused-scope", 1)
            .unwrap_err()
            .code,
        "RATE_LIMITED"
    );
    budget.release("plugin-0");
    budget
        .reserve("plugin-replacement", "unused-scope", 1)
        .unwrap();
}

#[test]
fn host_operation_bytes_are_bounded_and_cleared() {
    let mut budget = HostOperationBudget::default();
    budget
        .reserve("full", "scope", MAX_HOST_OPERATION_BYTES_PER_CALL)
        .unwrap();
    assert_eq!(
        budget.reserve("overflow", "scope", 1).unwrap_err().code,
        "RATE_LIMITED"
    );
    budget.clear();
    budget.reserve("after-rebuild", "scope", 1).unwrap();
    assert_eq!(budget.total.count, 1);
    assert_eq!(budget.total.bytes, 1);
}

#[tokio::test]
async fn binary_arguments_round_trip_through_sync_and_async_host_operations() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"export const meta={id:'fixture.binary-arguments',name:'Binary arguments',version:'1.0.0',protocol:1};
        export default hg=>({media:{resolvePlayback(){},async getDetail(){
            const bytes = new Uint8Array([9, 65, 66, 9]).subarray(1, 3);
            await hg.storage.set('record', {bytes, skipped:undefined});
            bytes.fill(90);
            const data = await hg.storage.get('record');
            return {text:hg.codec.utf8Decode(data.bytes), keys:Object.keys(data)};
        }}});"#;
    let meta = inspect(source).unwrap();
    let network = Arc::new(
        Network::new(
            meta.clone(),
            dir.path().into(),
            Some(false),
            Default::default(),
        )
        .unwrap(),
    );
    let store = Arc::new(Store::open(dir.path().join("store.json")).unwrap());
    let worker = Worker::spawn(
        source.into(),
        meta,
        json!({}),
        Value::Null,
        store,
        network,
        Default::default(),
        Default::default(),
        None,
        env!("CARGO_PKG_VERSION").into(),
    )
    .await
    .unwrap();
    let value = worker
        .call(
            "fixture-call".into(),
            "media.getDetail".into(),
            Transfer::Null,
            Duration::from_secs(3),
        )
        .await
        .unwrap();
    assert_eq!(value.json(), json!({"text":"AB","keys":["bytes"]}));
    worker.stop_and_wait().await.unwrap();
}
