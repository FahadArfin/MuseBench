use super::*;
use musebench_platform::ordinary_profile::{
    AppearanceError, SavedSiteSetup, SiteLaunchPreferences,
};

pub(super) type Selection = (String, String, String);
pub(super) struct LaunchReview {
    selection: Selection,
    versions: Value,
    setup: SavedSiteSetup,
}
fn error(e: AppearanceError) -> HostError {
    match e {
        AppearanceError::Conflict => HostError::Conflict,
        AppearanceError::Unknown => HostError::UnknownOutcome,
        AppearanceError::Unavailable | AppearanceError::Invalid => HostError::Rejected,
    }
}
pub(super) fn apply(
    profile: Arc<OrdinaryProfile>,
    sites: &mut NativeSites<'_, OrdinaryLocalSites>,
    pending: &mut Option<LaunchReview>,
    selection: Selection,
    next: Option<SiteLaunchPreferences>,
    deadline: Instant,
) -> Result<Value, HostError> {
    let (id, rev, hash) = &selection;
    let query = json!({"operation":"versions","id":id,"revision":rev,"draftHash":hash});
    let writing = next.is_some();
    let versions = sites
        .try_request(&query, deadline)?
        .ok_or(HostError::Stale)?;
    if versions["revision"] != *rev
        || versions["item"]["id"] != *id
        || versions["item"]["draftHash"] != *hash
        || !versions["versions"]
            .as_array()
            .is_some_and(|rs| rs.len() <= 30)
    {
        return Err(HostError::Stale);
    }
    if Instant::now() >= deadline {
        return Err(HostError::Stale);
    }
    let setup = if let Some(next) = next {
        let prior = pending.as_ref().ok_or(HostError::Stale)?;
        if prior.selection != selection || prior.versions != versions["versions"] {
            return Err(HostError::Stale);
        }
        if !next.version_id.is_empty() {
            let rows = versions["versions"].as_array().ok_or(HostError::Stale)?;
            let mut choices = rows.iter().filter(|row| row["id"] == next.version_id);
            let selected = choices.next().ok_or(HostError::Rejected)?;
            if choices.next().is_some() { return Err(HostError::Stale); }
            // Recheck the chosen immutable bundle and the reviewed draft at
            // save time. The library row alone cannot prove the files still
            // exist or that their actual contents match the review.
            let compare = json!({"operation":"compareVersion","revision":rev,"id":id,"draftHash":hash,
                "versionId":selected["id"],"versionHash":selected["hash"]});
            let inspected = sites.local_version(&compare, deadline)?;
            if inspected["versionHash"] != selected["hash"] || inspected["versionId"] != selected["id"]
                || Instant::now() >= deadline
            {
                return Err(HostError::Stale);
            }
        }
        prior.setup.save(&next).map_err(error)?
    } else {
        SavedSiteSetup::read(profile, id).map_err(error)?
    };
    if writing && sites.try_request(&query, deadline).ok().flatten().as_ref() != Some(&versions) {
        return Err(HostError::UnknownOutcome);
    }
    let result = json!({"id":id,"revision":rev,"draftHash":hash,"value":setup.value,"warning":setup.warning,"versions":versions["versions"]});
    *pending = Some(LaunchReview {
        selection,
        versions: versions["versions"].clone(),
        setup,
    });
    Ok(result)
}
