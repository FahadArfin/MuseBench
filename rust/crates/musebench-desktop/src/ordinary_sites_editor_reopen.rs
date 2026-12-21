use super::*;
pub(super) fn reopen(
    storage: &mut OrdinaryLocalSites,
    prior: &mut SitesReadBinding,
    id: &str,
    path: &str,
    deadline: Instant,
) -> Result<Value, HostError> {
    if !prior.editing_file(id, path) {
        return Err(HostError::Stale);
    }
    let mut fresh = SitesReadBinding::default();
    let mut actor = NativeSites {
        storage,
        sites_read: &mut fresh,
    };
    let mut run = |q: Value| {
        actor
            .try_request_sized(&q, deadline, true)?
            .ok_or(HostError::Stale)
    };
    let list = run(json!({"operation":"list"}))?;
    let item = list["items"]
        .as_array()
        .and_then(|r| r.iter().find(|v| v["id"] == id))
        .ok_or(HostError::Stale)?;
    let hash = item["draftHash"].as_str().ok_or(HostError::Stale)?;
    let rev = list["revision"].as_str().ok_or(HostError::Stale)?;
    let result = open_path(&mut actor, id, hash, rev, path, deadline)?;
    *prior = fresh;
    Ok(result)
}

/// Jump back to a parked edit through the same reviewed library, page and
/// file requests as the ordinary browser. Failed navigation must not change
/// the owner of the visible draft.
pub(super) fn resume(
    actor: &mut NativeSites<'_, OrdinaryLocalSites>,
    request: &Value,
    deadline: Instant,
) -> Result<Value, HostError> {
    if !exact(request, &["operation","id","revision","draftHash","file"])
        || !actor.sites_read.owns_local_writes() {
        return Err(HostError::Rejected);
    }
    let mut next = actor.sites_read.clone();
    let result = open_path(
        &mut NativeSites { storage: &mut *actor.storage, sites_read: &mut next },
        request["id"].as_str().ok_or(HostError::Rejected)?,
        request["draftHash"].as_str().ok_or(HostError::Rejected)?,
        request["revision"].as_str().ok_or(HostError::Rejected)?,
        request["file"].as_str().ok_or(HostError::Rejected)?,
        deadline,
    )?;
    *actor.sites_read = next;
    Ok(result)
}

fn open_path(
    actor: &mut NativeSites<'_, OrdinaryLocalSites>,
    id: &str,
    hash: &str,
    rev: &str,
    path: &str,
    deadline: Instant,
) -> Result<Value, HostError> {
    let opened = actor.try_request_sized(&json!({
        "operation":"open","id":id,"draftHash":hash,"revision":rev,
    }), deadline, true)?.ok_or(HostError::Stale)?;
    let result = if path == "index.html" {
        opened
    } else {
        let bytes = actor
            .storage
            .sites_bundle(id, hash)
            .map_err(|_| HostError::Stale)?
            .ok_or(HostError::Stale)?;
        let bundle =
            sites_bundle::read_editor_draft(&bytes, hash, None, true).ok_or(HostError::Stale)?;
        let offset = bundle
            .editable
            .iter()
            .position(|(name, _)| name == path)
            .ok_or(HostError::Stale)?
            / 8
            * 8;
        let page=actor.try_request_sized(&json!({"operation":"files","id":id,"draftHash":hash,"revision":rev,"offset":offset}),deadline,true)?.ok_or(HostError::Stale)?;
        actor.try_request_sized(&json!({"operation":"openFile","id":id,"draftHash":hash,"revision":rev,"file":path,"pageId":page["pageId"]}),deadline,true)?.ok_or(HostError::Stale)?
    };
    Ok(result)
}
