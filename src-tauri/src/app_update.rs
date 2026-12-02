#[derive(Clone, serde::Serialize)]
pub struct UpdateProgress {
    phase: &'static str,
    downloaded: u64,
    total: u64,
}

#[tauri::command]
pub async fn install_app_update(
    app: tauri::AppHandle,
    tag: String,
    on_progress: tauri::ipc::Channel<UpdateProgress>,
) -> Result<(), String> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    return windows::install(app, tag, on_progress).await;
    #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
    {
        let _ = (app, tag, on_progress);
        Err("這個平台請從發佈頁下載更新".into())
    }
}

#[cfg(any(test, all(target_os = "windows", target_arch = "x86_64")))]
mod windows {
    use reqwest::{redirect::Policy, Client};
    use semver::Version;
    use serde::Deserialize;
    use sha2::{Digest, Sha256};
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Write},
        path::Path,
        time::Duration,
    };
    use tauri::Manager;

    const LATEST: &str = "https://api.github.com/repos/jeff92002/HGhub/releases/latest";
    const DOWNLOAD: &str = "https://github.com/jeff92002/HGhub/releases/download";
    const LIMIT: u64 = 256 * 1024 * 1024;
    const RELEASE_INFO_LIMIT: usize = 4 * 1024 * 1024;
    static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        draft: bool,
        prerelease: bool,
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        size: u64,
        digest: Option<String>,
        state: String,
    }

    fn installer(
        release: &Release,
        tag: &str,
        current: &Version,
    ) -> Result<(String, u64, String), String> {
        let version =
            Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| "版本號無效")?;
        if release.draft
            || release.prerelease
            || release.tag_name != tag
            || !version.pre.is_empty()
            || !version.cmp_precedence(current).is_gt()
        {
            return Err("最新正式版本已變更，請重新檢查".into());
        }
        let name = format!("HGhub_{version}_x64-setup.exe");
        let asset = release
            .assets
            .iter()
            .find(|a| a.name == name && a.state == "uploaded")
            .ok_or("此版本尚未上載 Windows 安裝檔")?;
        let hash = asset
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("GitHub 未提供有效的安裝檔校驗碼")?;
        if !(1..=LIMIT).contains(&asset.size) {
            return Err("安裝檔大小無效".into());
        }
        Ok((
            format!("{DOWNLOAD}/{tag}/{name}"),
            asset.size,
            hash.to_ascii_lowercase(),
        ))
    }

    async fn release_info(mut response: reqwest::Response) -> Result<Release, String> {
        let mut data = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "無法讀取 GitHub 發佈資料")?
        {
            if chunk.len() > RELEASE_INFO_LIMIT - data.len() {
                return Err("GitHub 發佈資料過大".into());
            }
            data.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&data).map_err(|_| "GitHub 發佈資料無效".into())
    }

    // Keep this handle alive through CreateProcess. Windows will deny writers and
    // renames while the verified image is being selected for execution.
    fn verified_image(path: &Path, size: u64, expected: &str) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            options.share_mode(FILE_SHARE_READ);
        }
        let mut file = options.open(path).map_err(|_| "無法鎖定更新安裝檔")?;
        let mut sha = Sha256::new();
        let read = std::io::copy(&mut (&mut file).take(size + 1), &mut sha)
            .map_err(|_| "無法讀取更新安裝檔")?;
        if read != size || format!("{:x}", sha.finalize()) != expected {
            return Err("安裝檔校驗失敗，請重新下載".into());
        }
        Ok(file)
    }

    pub(super) async fn install(
        app: tauri::AppHandle,
        tag: String,
        on_progress: tauri::ipc::Channel<super::UpdateProgress>,
    ) -> Result<(), String> {
        let _guard = INSTALLING.try_lock().map_err(|_| "更新進行中")?;
        let client = Client::builder()
            .user_agent("HGhub-Updater")
            .https_only(true)
            .timeout(Duration::from_secs(300))
            .redirect(Policy::custom(|attempt| {
                let url = attempt.url();
                if attempt.previous().len() < 5
                    && url.scheme() == "https"
                    && matches!(
                        url.host_str(),
                        Some(
                            "release-assets.githubusercontent.com"
                                | "objects.githubusercontent.com"
                        )
                    )
                {
                    attempt.follow()
                } else {
                    attempt.error("更新下載位置無效")
                }
            }))
            .build()
            .map_err(|_| "無法建立更新連線")?;
        let response = client
            .get(LATEST)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| "無法從 GitHub 確認最新版本，請重新檢查")?;
        let release = release_info(response).await?;
        let (url, size, hash) = installer(&release, &tag, &app.package_info().version)?;
        let report = |phase, downloaded| {
            let _ = on_progress.send(super::UpdateProgress {
                phase,
                downloaded,
                total: size,
            });
        };
        report("downloading", 0);
        let mut response = client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| "下載失敗，請檢查網絡後重試")?;

        let dir = app
            .path()
            .app_cache_dir()
            .map_err(|_| "無法開啟更新資料夾")?
            .join("updates");
        std::fs::create_dir_all(&dir).map_err(|_| "無法建立更新資料夾")?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| "無法建立暫存檔")?;
        let mut sha = Sha256::new();
        let mut total = 0u64;
        let mut last_report = std::time::Instant::now();
        while let Some(chunk) = response.chunk().await.map_err(|_| "下載中斷，請重試")? {
            total += chunk.len() as u64;
            if total > size {
                return Err("下載大小與發佈資料不符".into());
            }
            file.write_all(&chunk)
                .map_err(|_| "儲存安裝檔失敗，請檢查磁碟空間")?;
            sha.update(&chunk);
            if last_report.elapsed() >= Duration::from_millis(200) || total == size {
                report("downloading", total);
                last_report = std::time::Instant::now();
            }
        }
        report("verifying", total);
        if total != size || format!("{:x}", sha.finalize()) != hash {
            return Err("安裝檔校驗失敗，請重新下載".into());
        }
        let path = dir.join("HGhub-update.exe");
        drop(file.persist(&path).map_err(|_| "無法儲存已驗證的安裝檔")?);
        let verified = tokio::task::spawn_blocking({
            let path = path.clone();
            move || verified_image(&path, size, &hash)
        })
        .await
        .map_err(|_| "無法完成安裝檔校驗")??;
        report("installing", total);
        std::process::Command::new(path)
            .args(["/UPDATE", "/P", "/R"])
            .spawn()
            .map_err(|_| "無法啟動更新安裝程式")?;
        drop(verified);
        app.exit(0);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn staged_image_must_match_release_bytes_at_launch() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("fixture.exe");
            let data = b"ordinary update test fixture";
            let hash = format!("{:x}", Sha256::digest(data));
            std::fs::write(&path, data).unwrap();
            let held = verified_image(&path, data.len() as u64, &hash).unwrap();
            #[cfg(windows)]
            assert!(OpenOptions::new().write(true).open(&path).is_err());
            drop(held);
            assert!(verified_image(&path, data.len() as u64 - 1, &hash).is_err());
            std::fs::write(&path, vec![0; data.len()]).unwrap();
            assert!(verified_image(&path, data.len() as u64, &hash).is_err());
        }

        #[test]
        fn accepts_only_the_matching_newer_stable_installer_with_digest() {
            let current = Version::parse("1.0.0").unwrap();
            let tag = "v1.0.1";
            let mut release = Release {
                tag_name: tag.into(),
                draft: false,
                prerelease: false,
                assets: vec![Asset {
                    name: "HGhub_1.0.1_x64-setup.exe".into(),
                    size: 20,
                    digest: Some(format!("sha256:{}", "AB".repeat(32))),
                    state: "uploaded".into(),
                }],
            };
            let (url, size, hash) = installer(&release, tag, &current).unwrap();
            assert_eq!(url, format!("{DOWNLOAD}/v1.0.1/HGhub_1.0.1_x64-setup.exe"));
            assert_eq!((size, hash), (20, "ab".repeat(32)));
            assert!(installer(&release, "v2.0.0", &current).is_err());
            assert!(installer(&release, tag, &Version::parse("1.0.1").unwrap()).is_err());
            release.draft = true;
            assert!(installer(&release, tag, &current).is_err());
            release.draft = false;
            release.assets[0].digest = None;
            assert!(installer(&release, tag, &current).is_err());
        }
    }
}
