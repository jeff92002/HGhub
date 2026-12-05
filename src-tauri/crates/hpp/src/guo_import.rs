//! Decode guoapp API v1 distribution files without extracting anything to disk.
use crate::{model::Meta, PluginError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use zip::ZipArchive;

pub(crate) const PACKAGE_LIMIT: usize = 8 * 1024 * 1024;
pub(crate) const METADATA_LIMIT: usize = 64 * 1024;

pub(crate) fn plugin_id(value: &Value) -> Result<String> {
    let id = value.as_str().unwrap_or_default();
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    if id.len() > 32
        || !id.bytes().next().is_some_and(valid)
        || !id.bytes().all(|c| valid(c) || matches!(c, b'_' | b'-'))
    {
        return Err(PluginError::invalid("小果模組 ID 無效"));
    }
    Ok(format!("guo.{id}"))
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Digests {
    #[serde(rename = "manifest.json")]
    manifest: String,
    #[serde(rename = "main.js")]
    main: String,
}

impl Digests {
    pub(super) fn verify_manifest(&self, bytes: &[u8]) -> Result<()> {
        self.verify("manifest.json", &self.manifest, bytes)
    }

    pub(super) fn verify_main(&self, bytes: &[u8]) -> Result<()> {
        self.verify("main.js", &self.main, bytes)
    }

    fn verify(&self, file: &str, expected: &str, bytes: &[u8]) -> Result<()> {
        if format!("{:x}", Sha256::digest(bytes)) != expected {
            return Err(PluginError::invalid(format!(
                "小果 {file} 的 SHA-256 與目錄不符"
            )));
        }
        Ok(())
    }
}

pub(super) fn index_source(entry: &Value, index_location: &str) -> Result<(String, Digests)> {
    let repo = entry["repo"].as_str().unwrap_or_default();
    let tag = entry["tag"].as_str().unwrap_or_default();
    let version = entry["version"].as_str().unwrap_or_default();
    let valid_repo = repo.split_once('/').is_some_and(|(owner, name)| {
        !owner.is_empty()
            && owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && !matches!(name, "" | "." | "..")
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    });
    if entry["api"] != 1
        || !entry["adult"].is_boolean()
        || !valid_repo
        || tag != format!("v{version}")
    {
        return Err(PluginError::invalid("小果目錄的模組版本或下載位置無效"));
    }
    crate::model::version(version)?;
    let digests: Digests = serde_json::from_value(entry["sha256"].clone())
        .map_err(|_| PluginError::invalid("小果目錄缺少 SHA-256"))?;
    for digest in [&digests.manifest, &digests.main] {
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(PluginError::invalid("小果目錄 SHA-256 格式無效"));
        }
    }
    let canonical = format!("https://raw.githubusercontent.com/{repo}/{tag}/manifest.json");
    // Keep using the selected raw-content or jsDelivr-style mirror for both hashed files.
    let location = url::Url::parse(index_location)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|mut u| {
            let path = if let Some(prefix) = u
                .path()
                .strip_suffix("/guoapp-modules/index/main/index.json")
            {
                format!("{prefix}/{repo}/{tag}/manifest.json")
            } else {
                let prefix = u
                    .path()
                    .strip_suffix("/guoapp-modules/index@main/index.json")?;
                format!("{prefix}/{repo}@{tag}/manifest.json")
            };
            u.set_path(&path);
            u.set_query(None);
            u.set_fragment(None);
            Some(String::from(u))
        })
        .unwrap_or(canonical);
    Ok((location, digests))
}

pub(super) fn source(manifest: Value, code: &[u8], js_limit: usize) -> Result<String> {
    if manifest["runtime"] != "js" || manifest["api"] != 1 {
        return Err(PluginError::new(
            "UNSUPPORTED",
            "只支援小果 JavaScript API 第 1 版模組",
        ));
    }
    if !manifest["adult"].is_boolean()
        || !manifest["hosts"]
            .as_array()
            .is_some_and(|hosts| hosts.iter().all(Value::is_string))
    {
        return Err(PluginError::invalid(
            "小果模組缺少有效的 adult 或 hosts 聲明",
        ));
    }
    let script =
        std::str::from_utf8(code).map_err(|_| PluginError::invalid("小果 main.js 必須為 UTF-8"))?;
    if script.trim().is_empty() || code.len() > js_limit {
        return Err(PluginError::invalid("小果 main.js 為空或超過宿主大小限制"));
    }
    let mut meta = json!({"id":plugin_id(&manifest["id"])?,"name":manifest["name"],
        "version":manifest["version"],"protocol":1,"description":manifest["description"].as_str().unwrap_or(""),
        "guoHosts":manifest["hosts"],"mature":manifest["adult"]});
    if manifest["id"] == "hongguo" && manifest["name"] == "红果" {
        meta["name"] = json!("紅果");
    }
    if manifest["capabilities"]
        .as_array()
        .is_some_and(|caps| caps.iter().any(|cap| cap == "mediaAuth"))
    {
        let paths = manifest["mediaAuthPaths"]
            .as_array()
            .filter(|paths| !paths.is_empty())
            .ok_or_else(|| PluginError::invalid("小果媒體認證缺少 mediaAuthPaths"))?;
        meta["guoMediaAuthPaths"] = json!(paths);
    }
    Meta::parse(meta.clone())?;
    // Both inputs are data. A module cannot close the factory or inject exports at inspection.
    let wrapped = format!(
        "export const meta = {meta};\nconst manifest = JSON.parse({});\nconst guoCode = {};\n{}\n{}",
        serde_json::to_string(&manifest.to_string()).expect("string serializes"),
        serde_json::to_string(script).expect("string serializes"),
        include_str!("guo_host.js"),
        include_str!("guo_adapter.js")
    );
    if wrapped.len() > js_limit {
        return Err(PluginError::invalid("轉為宿主插件後超過 2 MiB"));
    }
    Ok(wrapped)
}

pub(super) fn from_zip(bytes: Vec<u8>, js_limit: usize) -> Result<String> {
    // Limit directory allocation before the ZIP library allocates from untrusted counts.
    // Packages under 8 MiB need neither ZIP64 nor multiple disks.
    let directory_size = |tail: &[u8]| -> Option<usize> {
        let start = bytes.len().checked_sub(tail.len())?;
        let count = u16::from_le_bytes(tail.get(10..12)?.try_into().ok()?) as usize;
        let size = u32::from_le_bytes(tail.get(12..16)?.try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(tail.get(16..20)?.try_into().ok()?) as usize;
        let comment = u16::from_le_bytes(tail.get(20..22)?.try_into().ok()?) as usize;
        (tail.len() == 22 + comment
            && tail[4..8] == [0; 4]
            && tail[8..10] == tail[10..12]
            && count <= 4096
            && offset.checked_add(size) == Some(start)
            && !bytes
                .get(start.saturating_sub(20)..start)
                .is_some_and(|loc| loc.starts_with(b"PK\x06\x07")))
        .then_some(count)
    };
    // This reader can fall back to an earlier directory marker when a later one is corrupt.
    // Preflight all candidates so even that fallback cannot allocate an unchecked directory.
    let mut directories = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, sig)| *sig == b"PK\x05\x06");
    let directory = directories
        .next()
        .and_then(|(offset, _)| directory_size(&bytes[offset..]))
        .filter(|_| directories.next().is_none())
        .ok_or_else(|| PluginError::invalid("小果 ZIP 目錄無效、過大或格式不支援"))?;
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| PluginError::invalid("小果 ZIP 檔案無效"))?;
    if zip.len() != directory {
        return Err(PluginError::invalid("小果 ZIP 目錄數量不符或含有重複檔名"));
    }
    let mut manifest = None;
    let mut main = None;
    for i in 0..zip.len() {
        let file = zip
            .by_index_raw(i)
            .map_err(|_| PluginError::invalid("無法讀取小果 ZIP 目錄"))?;
        let name = file.name().replace('\\', "/");
        let name = name.strip_prefix("./").unwrap_or(&name);
        let (folder, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        if folder.contains('/') || matches!(folder, "." | "..") || name.starts_with('/') {
            continue;
        }
        let slot = match leaf {
            "manifest.json" => &mut manifest,
            "main.js" => &mut main,
            _ => continue,
        };
        if !file.is_file() || file.encrypted() || slot.replace((folder.to_owned(), i)).is_some() {
            return Err(PluginError::invalid(
                "小果 ZIP 包含重複、加密或無效的模組檔案",
            ));
        }
    }
    let ((folder, mi), (js_folder, ji)) = manifest
        .zip(main)
        .ok_or_else(|| PluginError::invalid("小果 ZIP 必須包含 manifest.json 和 main.js"))?;
    if folder != js_folder {
        return Err(PluginError::invalid("小果模組兩個檔案須位於同一目錄"));
    }
    let mut read = |i: usize, limit: usize| -> Result<Vec<u8>> {
        let file = zip
            .by_index(i)
            .map_err(|_| PluginError::invalid("小果 ZIP 壓縮格式不支援"))?;
        if file.size() > limit as u64 {
            return Err(PluginError::invalid("小果 ZIP 解壓後超過大小限制"));
        }
        let mut bytes = vec![];
        file.take((limit + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| PluginError::invalid("小果 ZIP 解壓或校驗失敗"))?;
        if bytes.len() > limit {
            return Err(PluginError::invalid("小果 ZIP 解壓後超過大小限制"));
        }
        Ok(bytes)
    };
    let metadata = read(mi, METADATA_LIMIT)?;
    let metadata =
        serde_json::from_slice(metadata.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&metadata))
            .map_err(|_| PluginError::invalid("小果 manifest.json 無效"))?;
    source(metadata, &read(ji, js_limit)?, js_limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            zip.start_file(
                *name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    const MANIFEST: &[u8] = br#"{"id":"demo","name":"Demo","runtime":"js","version":"1.2.3","api":1,"adult":false,"hosts":[]}"#;
    const MAIN: &[u8] = b"module.exports = {}; // quotes \"; export const meta = {};";

    #[test]
    fn guo_package_limits_and_file_selection() {
        let limit = 2 * 1024 * 1024;
        let packed = archive(&[
            ("sample/manifest.json", MANIFEST),
            ("sample/main.js", MAIN),
            ("README.md", b"extra"),
        ]);
        let converted = from_zip(packed, limit).unwrap();
        let direct = source(serde_json::from_slice(MANIFEST).unwrap(), MAIN, limit).unwrap();
        assert_eq!(converted, direct);
        assert!(converted.contains("\"guo.demo\""));
        for names in [
            ["../manifest.json", "../main.js"],
            ["a/manifest.json", "b/main.js"],
            ["manifest.json", "a/manifest.json"],
        ] {
            assert!(from_zip(archive(&[(names[0], MANIFEST), (names[1], MAIN)]), limit).is_err());
        }
        let bomb = archive(&[
            ("manifest.json", MANIFEST),
            ("main.js", &vec![b'x'; limit + 1]),
        ]);
        assert!(from_zip(bomb, limit).is_err());
    }

    #[test]
    fn guo_catalog_hashes_cover_original_bytes_and_pin_both_files() {
        let mut entry = json!({"api":1,"adult":false,"repo":"guoapp-modules/demo","tag":"v1.2.3","version":"1.2.3",
            "sha256":{"manifest.json":format!("{:x}",Sha256::digest(MANIFEST)), "main.js":format!("{:x}",Sha256::digest(MAIN))}});
        let (location, digests) = index_source(&entry, "index.json").unwrap();
        assert_eq!(
            location,
            "https://raw.githubusercontent.com/guoapp-modules/demo/v1.2.3/manifest.json"
        );
        digests.verify_manifest(MANIFEST).unwrap();
        digests.verify_main(MAIN).unwrap();
        assert!(digests.verify_main(b"module.exports = {}").is_err());
        assert!(digests.verify_manifest(b"{}").is_err());
        entry["repo"] = json!("a/..");
        assert!(index_source(&entry, "index.json").is_err());
        entry["repo"] = json!("guoapp-modules/demo");
        entry["tag"] = json!("v1.2.4?other");
        assert!(index_source(&entry, "index.json").is_err());
    }

    #[tokio::test]
    async fn guo_preview_zip_manifest_and_index() {
        use crate::PluginManager;
        let root = tempfile::tempdir().unwrap();
        let manager = PluginManager::open(root.path().join("data")).unwrap();
        let zip = root.path().join("demo.zip");
        std::fs::write(
            &zip,
            archive(&[("manifest.json", MANIFEST), ("main.js", MAIN)]),
        )
        .unwrap();
        let manifest_path = root.path().join("manifest.json");
        std::fs::write(&manifest_path, MANIFEST).unwrap();
        std::fs::write(root.path().join("main.js"), MAIN).unwrap();
        let catalog = root.path().join("index.json");
        std::fs::write(&catalog,json!({"format":1,"modules":[{"id":"demo","api":1,"adult":false,"name":"Demo","version":"1.2.3","repo":"guoapp-modules/demo","tag":"v1.2.3","sha256":{"manifest.json":"a".repeat(64),"main.js":"b".repeat(64)}}]}).to_string()).unwrap();
        for source in [zip, manifest_path, catalog] {
            let preview = manager
                .preview_import(vec![source.to_string_lossy().into_owned()], "guo-test")
                .await
                .unwrap();
            assert_eq!(preview.items.len(), 1);
            assert!(
                preview.items[0].error.is_none(),
                "{:?}",
                preview.items[0].error
            );
            assert_eq!(preview.items[0].id, "guo.demo");
            assert_eq!(preview.items[0].version, "1.2.3");
            manager.discard_import(&preview.token);
        }
    }
}
