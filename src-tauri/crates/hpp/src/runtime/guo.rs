//! The guo API v1 executes synchronously in its plugin's dedicated JS thread.
//! Network futures must run on the application runtime: polling them on the JS
//! worker's own current-thread reactor would deadlock while the script waits.
use super::*;

#[derive(Clone)]
pub(super) struct GuoIo {
    pub runtime: tokio::runtime::Handle,
    pub network: Arc<Network>,
    pub store: Arc<Store>,
}

impl GuoIo {
    pub fn run(
        &self,
        op: &str,
        params: Transfer,
        deadline: Instant,
        call: CancellationToken,
    ) -> Result<Transfer> {
        if call.is_cancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= deadline {
            return Err(PluginError::timeout());
        }
        match op {
            "loadState" => return self.store.operation("get", &params),
            "saveState" => {
                let Some(Transfer::String(value)) = params.field("value") else {
                    return Err(PluginError::invalid("小果儲存狀態必須為文字"));
                };
                return self
                    .store
                    .operation(if value.is_empty() { "delete" } else { "set" }, &params);
            }
            "request" | "sleep" | "playlist" => {}
            _ => return Err(PluginError::new("UNSUPPORTED", "未知的小果宿主操作")),
        }
        let network = self.network.clone();
        let playlist = op == "playlist";
        let sleep = if op == "sleep" {
            Some(Duration::from_millis(
                params.json()["ms"]
                    .as_u64()
                    .ok_or_else(|| PluginError::invalid("無效等待時間"))?
                    .min(60_000),
            ))
        } else {
            None
        };
        let cancel = call.child_token();
        let task_cancel = cancel.clone();
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        self.runtime.spawn(async move {
            let operation = async {
                if let Some(duration) = sleep {
                    tokio::time::sleep(duration).await;
                    Ok(Transfer::Null)
                } else if playlist {
                    network.guo_playlist(&params.json(), &task_cancel).await
                } else {
                    network.fetch(params, task_cancel.clone()).await
                }
            };
            let result = tokio::select! {
                biased;
                _ = task_cancel.cancelled() => Err(PluginError::cancelled()),
                _ = tokio::time::sleep_until(deadline.into()) => Err(PluginError::timeout()),
                result = operation => result,
            };
            let _ = send.send(result);
        });
        let result = recv.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        cancel.cancel();
        match result {
            Ok(result) => result,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(PluginError::timeout()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(PluginError::cancelled()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn guo_io_keeps_state_in_plugin_store_and_obeys_call_lifetime() {
        let dir = tempfile::tempdir().unwrap();
        let meta = Meta::parse(json!({
            "id":"guo.test","name":"Guo test","protocol":1,"version":"1.0.0","guoHosts":[]
        }))
        .unwrap();
        let store = Arc::new(Store::open(dir.path().join("storage.json")).unwrap());
        let network = Arc::new(
            Network::new(
                meta.clone(),
                dir.path().into(),
                Some(false),
                Default::default(),
            )
            .unwrap(),
        );
        let source = format!(
            r#"export const meta={};
            export default hg=>{{
                try {{ hg.guo.saveState("early", "bad"); throw Error("factory had storage"); }}
                catch(e) {{ if (e.code!=="UNSUPPORTED") throw e; }}
                return {{media:{{
                    getDetail({{wait}}){{
                        try {{ hg.guo.playlist({{url:"https://not-allowed.invalid/test.m3u8"}}); throw Error("allowed outside resolution"); }}
                        catch (error) {{ if(error.code!=="UNSUPPORTED") throw error; }}
                        if (wait) {{ hg.guo.saveState("waiting","yes"); hg.guo.sleep(wait); }}
                        hg.guo.saveState("removed","old");
                        hg.guo.saveState("removed","");
                        if (hg.guo.loadState("removed") !== null) throw Error("saved empty state");
                        hg.guo.saveState("id","episode");
                        return {{value:hg.guo.loadState("id"), missing:hg.guo.loadState("missing")}};
                    }}, resolvePlayback(){{}}
                }}}};
            }};"#,
            serde_json::to_string(&meta).unwrap()
        );
        let worker = Worker::spawn(
            source,
            meta,
            json!({}),
            Value::Null,
            store.clone(),
            network,
            Default::default(),
            Default::default(),
            None,
            "test".into(),
        )
        .await
        .unwrap();
        let invoke = |id: &str, wait: u64, budget| {
            worker.call(
                id.into(),
                "media.getDetail".into(),
                Transfer::from_json(json!({"wait":wait})),
                budget,
            )
        };
        let result = invoke("normal", 0, Duration::from_secs(1))
            .await
            .unwrap()
            .json();
        assert_eq!(result, json!({"value":"episode","missing":null}));
        assert_eq!(
            store
                .operation("get", &Transfer::from_json(json!({"key":"early"})))
                .unwrap()
                .json(),
            json!({"found":false})
        );
        let waiting = invoke("cancelled", 20_000, Duration::from_secs(30));
        let cancel = async {
            tokio::time::timeout(Duration::from_secs(2), async {
                let query = Transfer::from_json(json!({"key":"waiting"}));
                while store.operation("get", &query).unwrap().json()["found"] == false {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            worker.cancel("cancelled");
        };
        let (cancelled, _) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(waiting, cancel)
        })
        .await
        .unwrap();
        assert_eq!(cancelled.unwrap_err().code, "CANCELLED");
        assert_eq!(
            invoke("expired", 1000, Duration::from_millis(100))
                .await
                .unwrap_err()
                .code,
            "TIMEOUT"
        );
        worker.stop_and_wait().await.unwrap();
    }
}
