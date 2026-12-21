use super::*;
use musebench_core::work::{json::js_stringify, legacy_artifact::Artifact, legacy_artifact_site};
use musebench_platform::ordinary_profile::OrdinaryWorkLibrary;
use sha2::{Digest, Sha256};

fn work_source_error(error: musebench_platform::ordinary_profile::ProfileError) -> HostError {
    use musebench_platform::ordinary_profile::ProfileError;
    match error {
        ProfileError::InvalidRequest => HostError::Rejected,
        ProfileError::CleanupUnknownAfterInvalidRequest
        | ProfileError::CleanupUnknownAfterCreationFailed => HostError::UnknownOutcome,
        _ => HostError::Stale,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn work_source_errors_preserve_rejection_and_uncertain_cleanup() {
    use musebench_platform::ordinary_profile::ProfileError;
    assert_eq!(work_source_error(ProfileError::InvalidRequest), HostError::Rejected);
    assert_eq!(work_source_error(ProfileError::IdentityChanged), HostError::Stale);
    assert_eq!(work_source_error(ProfileError::MissingEntry), HostError::Stale);
    assert_eq!(work_source_error(ProfileError::CleanupUnknownAfterCreationFailed), HostError::UnknownOutcome);
    assert_eq!(work_source_error(ProfileError::CleanupUnknownAfterInvalidRequest), HostError::UnknownOutcome);
}

pub(super) struct WorkSources {
    library: OrdinaryWorkLibrary,
    review: Option<(String, String, Value)>,
}
impl WorkSources {
    pub(super) fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, HostError> {
        Ok(Self {
            library: OrdinaryWorkLibrary::open(profile).map_err(|_| HostError::Rejected)?,
            review: None,
        })
    }
    fn digest(a: &Artifact) -> Result<String, HostError> {
        Ok(format!(
            "{:x}",
            Sha256::digest(
                js_stringify(a.value())
                    .map_err(|_| HostError::Rejected)?
                    .as_bytes()
            )
        ))
    }
    pub(super) fn run<S: OrdinarySitesStorage>(
        &mut self,
        sites: &mut NativeSites<'_, S>,
        p: &Value,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        if Instant::now() >= deadline {
            return Err(HostError::Rejected);
        }
        match p["operation"].as_str() {
            Some("workSources") if exact(p, &["operation", "cursor"])
                || exact(p, &["operation", "cursor", "query"]) => {
                self.review = None;
                let query = p.get("query").map_or(Some(""), Value::as_str).ok_or(HostError::Rejected)?;
                if query.encode_utf16().count() > 500 || query.chars().any(char::is_control) {
                    return Err(HostError::Rejected);
                }
                let cursor = if p["cursor"].is_null() {
                    None
                } else {
                    Some(p["cursor"].as_str().ok_or(HostError::Rejected)?)
                };
                // The picker replaces its page. Discard the old page's issued
                // IDs, and bind the cursor to the original search and manifest.
                let page = match cursor {
                    None => self.library.list(query,None,None),
                    Some(key) => self.library.next_visible_page(query,key,&Default::default()),
                }.map_err(work_source_error)?;
                if Instant::now() >= deadline { return Err(HostError::Rejected); }
                let items = page
                    .items
                    .into_iter()
                    .filter(|row| {
                        row.document_revision.is_none()
                            && matches!(
                                row.kind.as_str(),
                                "dashboard" | "motion" | "document" | "slides"
                            )
                    })
                    .map(|row| json!({"id":row.id,"title":row.title,"kind":row.kind}))
                    .collect::<Vec<_>>();
                Ok(json!({"items":items,"next":page.next_cursor}))
            }
            Some("workReview") if exact(p, &["operation", "id", "revision"]) => {
                self.review = None;
                let id = p["id"].as_str().ok_or(HostError::Rejected)?;
                let a = self
                    .library
                    .legacy_artifact(id)
                    .map_err(|_| HostError::Stale)?;
                let digest = Self::digest(&a)?;
                self.review = Some((id.to_owned(), digest.clone(), p["revision"].clone()));
                Ok(
                    json!({"id":id,"digest":digest,"title":a.title(),"kind":a.kind(),"sources":a.value()["sources"].as_array().map_or(0,Vec::len)}),
                )
            }
            Some("workCopy") if exact(p, &["operation", "id", "digest", "revision"]) => {
                let (id, expected, revision) = self.review.take().ok_or(HostError::Stale)?;
                if p["id"] != id || p["digest"] != expected || p["revision"] != revision {
                    return Err(HostError::Stale);
                }
                let a = self
                    .library
                    .legacy_artifact(&id)
                    .map_err(|_| HostError::Stale)?;
                if Self::digest(&a)? != expected {
                    return Err(HostError::Stale);
                }
                let nonce = sites_edit::native_id()
                    .ok_or(HostError::Rejected)?
                    .replace('-', "");
                let html = legacy_artifact_site::render(&a, &nonce).ok_or(HostError::Rejected)?;
                // Re-read the exact selected artifact immediately before durable creation.
                // No workspace source files, project data or private chats enter the bundle.
                sites.save_import(
                    revision.as_str().map(str::to_owned),
                    None,
                    a.title(),
                    "work",
                    "Published from a private Work artifact.",
                    vec![("index.html".to_owned(), html.into_bytes())],
                    || {
                        self.library
                            .legacy_artifact(&id)
                            .ok()
                            .and_then(|a| Self::digest(&a).ok())
                            .as_deref()
                            == Some(&expected)
                    },
                    deadline,
                )
            }
            _ => Err(HostError::Rejected),
        }
    }
}
