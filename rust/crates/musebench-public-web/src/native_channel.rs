use super::{get, Body, CheckError, Url, Value, MAX_LIST, REPO};
use CheckError::{Invalid, Unavailable};

pub const INSTALLER: &str =
    "https://github.com/FahadArfin/MuseBench/releases/download/native-stable/MuseBench.appinstaller";

fn version(name: &str) -> Option<[u16; 4]> {
    let s = name.strip_prefix("MuseBench-")?.strip_suffix("-x64.msix")?;
    let mut fields = s.split('.');
    let mut v = [0; 4];
    for part in &mut v {
        let raw = fields.next()?;
        *part = raw.parse().ok()?;
        if part.to_string() != raw { return None; }
    }
    (fields.next().is_none() && v[3] == 0).then_some(v)
}

// GitHub advertises availability only. Windows verifies publisher and package identity.
fn listing(bytes: &[u8]) -> Result<[u16; 4], CheckError> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
    if data["draft"] != false || data["prerelease"] != false || data["tag_name"] != "native-stable" {
        return Err(Invalid);
    }
    let mut descriptor = false;
    let mut latest = None;
    for asset in data["assets"].as_array().ok_or(Invalid)? {
        let name = asset["name"].as_str().ok_or(Invalid)?;
        if asset["state"] != "uploaded" || asset["size"].as_u64().unwrap_or(0) == 0 ||
            asset["browser_download_url"] != format!("https://github.com/{REPO}/releases/download/native-stable/{name}") {
            continue;
        }
        if name == "MuseBench.appinstaller" { descriptor = true; }
        if let Some(v) = version(name) { latest = latest.max(Some(v)); }
    }
    latest.filter(|_| descriptor).ok_or(Invalid)
}

pub fn check() -> Result<[u16; 4], CheckError> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_| Unavailable)?;
    let url = Url::parse(&format!("https://api.github.com/repos/{REPO}/releases/tags/native-stable")).map_err(|_| Invalid)?;
    let result = runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(15), get(&url, true, MAX_LIST)).await
    });
    runtime.shutdown_timeout(std::time::Duration::ZERO);
    match result.map_err(|_| Unavailable)?? {
        Body::Data(bytes) => listing(&bytes),
        _ => Err(Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn native_channel_ignores_legacy_and_preview_assets() {
        let asset = |n: &str| json!({"name": n, "state":"uploaded", "size":42,
            "browser_download_url": format!("https://github.com/{REPO}/releases/download/native-stable/{n}")});
        let mut doc = json!({"draft":false, "prerelease":false, "tag_name":"native-stable",
            "assets":[asset("MuseBench.appinstaller"),asset("MuseBench-1.9.0.0-x64.msix"),
            asset("MuseBench-1.10.0.0-x64.msix"),asset("MuseBench-2.0.0.0-x64.exe")]});
        let read = |v: &Value| listing(v.to_string().as_bytes());
        assert_eq!(read(&doc), Ok([1,10,0,0]));
        doc["prerelease"] = json!(true);
        assert!(read(&doc).is_err());
        doc["prerelease"] = json!(false);
        doc["assets"][0]["browser_download_url"] = json!("https://example.org/");
        assert!(read(&doc).is_err());
        assert_eq!(version("MuseBench-1.10.70000.0-x64.msix"), None);
    }
}
