use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRelease {
    current_version: String,
    latest_version: String,
    release_url: String,
}

#[tauri::command]
pub async fn check_app_update(app: tauri::AppHandle) -> Result<Option<AppRelease>, String> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("DBTerm/", env!("CARGO_PKG_VERSION")))
        .build().map_err(|e| format!("无法初始化更新检查：{e}"))?;
    let response = client.get("https://api.github.com/repos/Sorigedo/DBTerm/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send().await.map_err(|e| format!("无法连接更新服务：{e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    let release: GitHubRelease = response.error_for_status()
        .map_err(|e| format!("更新服务暂时不可用：{e}"))?
        .json().await.map_err(|e| format!("无法读取版本信息：{e}"))?;
    if release.draft || release.prerelease { return Ok(None); }
    Ok(Some(AppRelease {
        current_version: app.package_info().version.to_string(),
        latest_version: release.tag_name,
        release_url: "https://github.com/Sorigedo/DBTerm/releases/latest".into(),
    }))
}
