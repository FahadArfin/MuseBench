// A commit from a different member changes the digest of the entire local
// hub. Reauthenticate against the protected selection and read the current
// page. Never substitute a new digest into a write the user already reviewed.
fn continued_owner_view(previous: &Value, fresh: &Value, serial: u64, page: Option<&str>) -> bool {
    previous["snapshot"]["self"]["role"] == "owner"
        && fresh["serial"] == serial
        && fresh["conflict"] == false
        && fresh["page"]["id"].as_str() == page
        && guest_projection::continues(previous, fresh)
        && serde_json::to_vec(fresh).is_ok_and(|v| v.len() <= 800_000)
}

fn owner_edit_recovery(
    storage: &impl SpacesStorage,
    digest: &str,
    database: &str,
    previous: &Value,
    params: &Value,
    deadline: Instant,
) -> Result<(String, Value), SpacesRequestError> {
    use SpacesRequestError::{Rejected, Stale};
    // Only called after a rejected native transaction, never an uncertain
    // commit. Recheck the original target before treating it as a conflict.
    let serial = previous["serial"].as_u64()
        .filter(|v| *v < 9_007_199_254_740_991).ok_or(Rejected)? + 1;
    let page = previous["page"]["id"].as_str();
    let offset = usize::try_from(previous["discussion"]["offset"].as_u64().ok_or(Stale)?)
        .map_err(|_| Stale)?;
    let (updated, mut fresh) = storage.spaces_cold_view(digest, page, offset, serial, deadline)
        .map_err(|_| Stale)?.ok_or(Stale)?;
    if Instant::now() >= deadline || !continued_owner_view(previous, &fresh, serial, page)
        || fresh["discussion"]["offset"] != previous["discussion"]["offset"]
    {
        return Err(Stale);
    }
    reviewed_edit_fields(previous, params)?;
    if updated == database {
        // Invalid input or a full space is not a membership failure.
        return Err(Rejected);
    }
    fresh["conflict"] = Value::Bool(true);
    Ok((updated, fresh))
}
