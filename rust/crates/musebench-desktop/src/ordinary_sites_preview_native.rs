//! The original Sites custom scheme serves validated bundle bytes with a fixed
//! per-site origin and response policy. The existing WebView owner checks those
//! headers again before admitting any document or resource.
use super::{sites_bundle, sites_edit};
use base64::{Engine, engine::general_purpose::STANDARD};
use musebench_core::retained_services_protocol::{PreviewBundle, PreviewResource};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

fn asset_url(origin: &str, path: &str) -> Option<String> {
    let mut url = String::from(origin);
    url.push('/');
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'/' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            url.push(byte as char);
        } else {
            write!(url, "%{byte:02X}").ok()?;
        }
    }
    (url.len() - origin.len() <= 1600 && url.len() <= 3000).then_some(url)
}

pub(super) fn bundle(id: &str, hash: &str, bytes: &[u8]) -> Option<PreviewBundle> {
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
    {
        return None;
    }
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let origin = format!("musebench-site://{id}.{hash}.preview");
    let policy = format!(
        "default-src 'none'; script-src {origin} 'unsafe-inline'; style-src {origin} 'unsafe-inline'; img-src {origin} data:; font-src {origin} data:; connect-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; object-src 'none'; media-src 'none'; base-uri {origin}; form-action 'none'; sandbox allow-scripts"
    );
    let mut rows = Vec::new();
    sites_bundle::scan_draft(bytes, hash, None, |path, data, digest| {
        let headers = BTreeMap::from([
            ("content-type".into(), sites_edit::mime(path)?.into()),
            ("cache-control".into(), "no-store".into()),
            ("x-content-type-options".into(), "nosniff".into()),
            ("referrer-policy".into(), "no-referrer".into()),
            ("access-control-allow-origin".into(), "*".into()),
            ("content-security-policy".into(), policy.clone()),
        ]);
        rows.push((
            path.to_owned(),
            PreviewResource {
                url: asset_url(&origin, path)?,
                headers,
                bytes: data.len(),
                sha256: digest.to_owned(),
                body: STANDARD.encode(data),
            },
        ));
        Some(())
    })?;
    rows.sort_unstable_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    Some(PreviewBundle {
        offset: 0,
        total_resources: rows.len(),
        id: sites_edit::native_id()?,
        expires_at: u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis(),
        )
        .ok()?
        .checked_add(120000)?,
        hash: hash.into(),
        url: asset_url(&origin, "index.html")?,
        resources: rows.into_iter().map(|(_, r)| r).collect(),
    })
}

/// Only a native selection reviewed on this same background owner may open a
/// preview. File reads and the preview partition are rooted in its live leases.
pub(super) fn prepare(
    storage: &impl musebench_platform::ordinary_profile::OrdinarySitesStorage,
    binding: &super::SitesReadBinding,
    (item, revision, draft_hash): (String, String, String),
    resources: impl FnOnce(
        &str,
        &str,
    ) -> Result<
        musebench_platform::process::OrdinarySitesPreviewResources,
        musebench_platform::process::ProcessError,
    >,
    deadline: std::time::Instant,
) -> Result<super::PreparedSitesPreview, super::HostError> {
    use super::HostError;
    let check_time = || {
        if std::time::Instant::now() < deadline {
            Ok(())
        } else {
            Err(HostError::Rejected)
        }
    };
    check_time()?;
    let review = binding.pending_review().ok_or(HostError::Stale)?;
    let selected = &review["selection"];
    if !binding.owns_local_writes()
        || selected["id"] != item
        || selected["draftHash"] != draft_hash
        || review["revision"] != revision
    {
        return Err(HostError::Stale);
    }
    if !storage
        .sites_cold_selection_available()
        .map_err(|_| HostError::Rejected)?
    {
        return Err(HostError::Rejected);
    }
    let check_library = || {
        let bytes = storage.sites_library().map_err(|_| HostError::Rejected)?;
        if binding.matches_revision(bytes.as_deref()) {
            Ok(())
        } else {
            Err(HostError::Stale)
        }
    };
    check_library()?;
    let owner = resources(&item, &draft_hash).map_err(|_| HostError::Rejected)?;
    let bytes = storage
        .sites_bundle(&item, &draft_hash)
        .map_err(|_| HostError::Rejected)?
        .ok_or(HostError::Stale)?;
    if selected["bundleRevision"] != format!("{:x}", Sha256::digest(&bytes)) {
        return Err(HostError::Stale);
    }
    let response = bundle(&item, &draft_hash, &bytes).ok_or(HostError::Stale)?;
    check_time()?;
    check_library()?;
    let spec = crate::retained_site_preview::PreviewSpec::prepare_ordinary(owner, response)
        .map_err(|_| HostError::Rejected)?;
    check_time()?;
    Ok(super::PreparedSitesPreview {
        item,
        revision,
        draft_hash,
        spec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn native_site_preview_matches_original_site_responses() {
        // Generated with the de210cc7 oracle below from fictional site files.
        let oracle: Value = serde_json::from_str(include_str!(
            "../../../../test/fixtures/sites-preview-de210cc7.json"
        ))
        .unwrap();
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        if repo.join("src/compat/site-preview-source.mjs").is_file() {
            assert_eq!(original_site_responses(&repo), oracle);
        }
        let bytes = serde_json::to_vec(&oracle["bundle"]).unwrap();
        let id = oracle["siteId"].as_str().unwrap();
        let hash = oracle["bundle"]["hash"].as_str().unwrap();
        let built = bundle(id, hash, &bytes).expect("canonical source bundle");
        assert_eq!(built.url, oracle["url"]);
        assert_eq!(
            serde_json::to_value(&built.resources).unwrap(),
            oracle["resources"]
        );
        assert_eq!(built.total_resources, 6);
        let mut changed = oracle["bundle"].clone();
        changed["files"][0]["data"] = json!("eA==");
        assert!(bundle(id, hash, &serde_json::to_vec(&changed).unwrap()).is_none());
    }

    fn original_site_responses(repo: &std::path::Path) -> Value {
        let source = r#"
import {bundleFromFiles} from './src/sites/files.mjs';
import {sitePreviewUrl} from './electron/sites-protocol.mjs';
import {prepareSitePreviewBundle} from './src/compat/site-preview-source.mjs';
const siteId='11111111-1111-4111-8111-111111111111';
const bundle=bundleFromFiles([
  {path:'index.html',data:'<script src="app.js"></script>'}, {path:'app.js',data:'document.title="Local preview"'},
  {path:'about/index.html',data:'Nested page'}, {path:'assets/\u{1f600}.css',data:'h1{}'},
  {path:'assets/\uE000.png',data:Buffer.from([0,255,12])}, {path:"assets/a!'b.txt",data:'Text'}
]);
const result=await prepareSitePreviewBundle({bundle,siteId,draftHash:bundle.hash,previewUrl:sitePreviewUrl(siteId,bundle.hash)});
const resources=result.manifest.resources.map((res,i)=>({...res,body:result.buffers[i].toString('base64')}));
console.log(JSON.stringify({bundle,siteId,url:result.manifest.url,resources}));
"#;
        let out = std::process::Command::new("node")
            .current_dir(repo)
            .args(["--input-type=module", "-e", source])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
}
