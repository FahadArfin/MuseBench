//! Synchronize a source-authored v1 artifact and its original preview cache.
use super::super::work_publication::{
    CatalogSlot, DestinationBefore, WorkPublicationPhase as Phase,
};
use super::*;
use musebench_core::work::{
    document::utc_timestamp,
    json::js_stringify,
    legacy_artifact::{Artifact, MAX_BYTES},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use WorkSaveError::{Compatibility, Rejected, Unknown};
type Result<T> = std::result::Result<T, WorkSaveError>;

pub struct LegacyRefresh {
    pub artifact: Option<Artifact>,
    pub warning: Option<String>,
    pub changed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RefreshIntent {
    item: String,
    timestamp: String,
    record_before: String,
    previous_cache: Option<String>,
    canonical: String,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn record_hash(record: &Value) -> Result<String> {
    Ok(digest(
        js_stringify(record).map_err(|_| Rejected)?.as_bytes(),
    ))
}
impl RefreshIntent {
    fn valid(&self, id: &str) -> bool {
        let hash = |s: &str| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        self.item == id
            && utc_timestamp(&self.timestamp)
            && hash(&self.record_before)
            && hash(&self.canonical)
            && self.previous_cache.as_deref().is_none_or(hash)
    }
    fn new(id: &str, record: &Value, old: &Option<HeldBytes>, canonical: String) -> Result<Self> {
        Ok(Self {
            item: id.into(),
            timestamp: save::utc(),
            record_before: record_hash(record)?,
            previous_cache: old.as_ref().map(|s| digest(&s.bytes)),
            canonical,
        })
    }
}
fn optional(file: std::result::Result<HeldBytes, ProfileError>) -> Result<Option<HeldBytes>> {
    match file {
        Ok(f) => Ok(Some(f)),
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn marker_name(id: &str) -> String {
    format!("musebench-refresh-{id}.json")
}
fn remove_intent(lease: &OrdinaryWorkWriteLease, leaf: &str, held: HeldBytes) -> Result<()> {
    let identity = file_identity(&held._file)?;
    drop(held);
    let handle = open_relative_for_delete(&lease.held[0].file, leaf, true)?;
    check_regular(&handle, identity)?;
    mark_delete_on_close(&handle)?;
    Ok(())
}
impl OrdinaryWorkLibrary {
    pub fn refresh_legacy_item(&mut self, id: &str, required: bool) -> Result<LegacyRefresh> {
        self.viewed = None;
        self.legacy_selection = None;
        let mut read = self.legacy_source_workspace(id)?;
        let kind = read.manifest["items"][read.index]["item"]["kind"]
            .as_str()
            .ok_or(Rejected)?
            .to_owned();
        let cached = optional(self.file(&format!("work/artifacts/{id}.json"), MAX_BYTES))?;
        let verified = |f: &HeldBytes| {
            let artifact = Artifact::from_bytes(&f.bytes).map_err(|error| error.message)?;
            if artifact.kind() != kind {
                return Err("Artifact kind must match this Work item.".to_string());
            }
            Ok(artifact)
        };
        let prior = cached.as_ref().map(&verified).transpose();
        let (workspace, oversize) = match self.root_file(
            MigrationRoot::NewProjects,
            &format!("musebench-native-workspaces/work-{id}/work-artifact.json"),
            MAX_BYTES,
        ) {
            Err(ProfileError::InvalidRequest) => (None, true),
            result => (optional(result)?, false),
        };
        let source = workspace.as_ref().map(verified).transpose();
        let artifact = match source {
            Ok(Some(artifact)) => artifact,
            unavailable => {
                let reason = match unavailable {
                    Err(message) => Some(message),
                    _ if oversize => {
                        Some("Work file exceeds the 512 KiB limit or is not a regular file.".into())
                    }
                    _ if required || matches!(prior, Ok(Some(_))) => {
                        Some("The workspace artifact is missing.".into())
                    }
                    _ => None,
                };
                let warning = reason
                    .map(|message| format!("Artifact could not be refreshed: {message}"))
                    .or_else(|| {
                        prior
                            .as_ref()
                            .err()
                            .map(|message| format!("Saved preview could not be read: {message}"))
                    });
                return Ok(LegacyRefresh {
                    artifact: prior.ok().flatten(),
                    warning,
                    changed: false,
                });
            }
        };
        let prior = prior.ok().flatten();
        let bytes = js_stringify(artifact.value())
            .map_err(|_| Compatibility)?
            .into_bytes();
        let canonical = digest(&bytes);
        let cache_matches = prior
            .as_ref()
            .and_then(|a| js_stringify(a.value()).ok())
            .is_some_and(|s| s.as_bytes() == bytes);
        let leaf = marker_name(id);
        let mut marker = optional(self.file(&format!("work/{leaf}"), 4096))?;
        if cache_matches && marker.is_none() {
            self.legacy_selection = Some((id.into(), Sha256::digest(&bytes).into()));
            self.roots.revalidate()?;
            return Ok(LegacyRefresh {
                artifact: Some(artifact),
                warning: None,
                changed: false,
            });
        }
        let mut durable = marker
            .as_ref()
            .map(|m| serde_json::from_slice::<RefreshIntent>(&m.bytes).map_err(|_| Compatibility))
            .transpose()?;
        if durable.as_ref().is_some_and(|m| !m.valid(id)) {
            return Err(Compatibility);
        }
        let mut lease = self.roots.acquire_work_destinations(id, false, false)?;
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Rejected)?;
        let record = &mut read.manifest["items"][read.index];
        let current_hash = record_hash(record)?;
        if let Some(intent) = &durable {
            let recorded = record["artifactUpdatedAt"] == intent.timestamp
                && record["item"]["updatedAt"] == intent.timestamp;
            if cache_matches && recorded
                || intent.canonical != canonical
                || intent.record_before != current_hash
            {
                // A newer valid workspace or record supersedes an unfinished cache refresh.
                // Retire only the private intent. The current record is the next transaction's basis.
                remove_intent(&lease, &leaf, marker.take().ok_or(Rejected)?)?;
                durable = None;
            } else if !cache_matches
                && intent.previous_cache != cached.as_ref().map(|c| digest(&c.bytes))
            {
                return Err(Rejected);
            }
        }
        if cache_matches && durable.is_none() {
            self.legacy_selection = Some((id.into(), Sha256::digest(&bytes).into()));
            return Ok(LegacyRefresh {
                artifact: Some(artifact),
                warning: None,
                changed: false,
            });
        }
        let intent = match durable {
            Some(intent) => intent,
            None => {
                let intent = RefreshIntent::new(id, record, &cached, canonical)?;
                let tmp = format!(".work-refresh-{}.tmp", save::random_uuid()?);
                let file = create::create_bytes(
                    &lease.held[0],
                    &tmp,
                    &serde_json::to_vec(&intent).map_err(|_| Rejected)?,
                )?;
                if super::super::fresh_controller::rename_new(&file, &leaf).is_err() {
                    let _ = mark_delete_on_close(&file);
                    return Err(Rejected);
                }
                drop(file);
                marker = Some(self.file(&format!("work/{leaf}"), 4096)?);
                intent
            }
        };
        record["item"]["updatedAt"] = intent.timestamp.clone().into();
        record["artifactUpdatedAt"] = intent.timestamp.into();
        let manifest = js_stringify(&read.manifest)
            .map_err(|_| Rejected)?
            .into_bytes();
        saved_library::manifest(&manifest).ok_or(Rejected)?;
        let stage = save::Staged::new(&lease, Phase::Manifest, &manifest)?;
        let before = DestinationBefore::Present {
            identity: file_identity(&read.file._file)?,
            bytes: read.file.bytes.len() as u64,
            sha256: read.review.catalog,
        };
        let result = (|| {
            let _cache_file = if cache_matches {
                None
            } else {
                let dirs = media::open_or_create_chain(&lease.held[0], &["artifacts"])?;
                Some(media::publish_reviewed_catalog(
                    &mut lease,
                    &dirs,
                    cached,
                    &bytes,
                    &|| true,
                    CatalogSlot::LegacyPreview,
                )?)
            };
            self.roots.revalidate()?;
            drop(read.file);
            stage.publish(&mut lease, 0, before)?;
            let published = self.manifest_file()?.ok_or(Unknown)?;
            if published.bytes != manifest {
                return Err(Unknown);
            }
            remove_intent(&lease, &leaf, marker.ok_or(Unknown)?)?;
            Ok(())
        })();
        if let Err(e) = result {
            stage.discard(&lease);
            if lease.dispatched || e == Unknown {
                self.write_unknown = true;
                lease.fence_unknown();
                return Err(Unknown);
            }
            return Err(e);
        }
        lease.finish_after_verified_readback().map_err(|_| {
            self.write_unknown = true;
            Unknown
        })?;
        self.update_legacy_catalog(id, &manifest, &read.manifest["items"][read.index]["item"])?;
        self.legacy_selection = Some((id.into(), Sha256::digest(&bytes).into()));
        Ok(LegacyRefresh {
            artifact: Some(artifact),
            warning: None,
            changed: true,
        })
    }
}
