use super::*;

// Retain both the native database exclusion and the Windows deny-write handle
// until the protected payer has been published. Never recover a live WAL here.
pub(in super::super) struct BillingIdle<'a> {
    _lease: database_access::Lease<'a>,
    _file: Option<File>,
}

pub(in super::super) fn reserve_billing_idle(
    roots: &OrdinarySourceRoots,
) -> std::result::Result<BillingIdle<'_>, native_billing::NativeBillingError> {
    use native_billing::NativeBillingError::{Busy, Unavailable};
    let deadline = Instant::now() + Duration::from_secs(2);
    let lease = roots.controller_access().read(deadline).map_err(|_| Busy)?;
    clean(roots).map_err(|_| Busy)?;
    match open_relative(
        roots.controller_directory(),
        "musebench.sqlite",
        false,
        true,
    ) {
        Err(ProfileError::MissingEntry) => {
            return Ok(BillingIdle {
                _lease: lease,
                _file: None,
            })
        }
        Err(_) => return Err(Unavailable),
        Ok(file) => drop(file),
    }
    let file = database_file(roots, 1).map_err(|_| Busy)?;
    let mut db = immutable_connection(&file).map_err(|_| Unavailable)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline)).map_err(|_| Unavailable)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")
        .map_err(|_| Unavailable)?;
    current_schema(&db).map_err(|_| Unavailable)?;
    // Bound both JSON work and the number of records. No transcript or identifier
    // escapes this reader. Unknown JSON/state is unavailable, not evidence of idle.
    let unsupported: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM app WHERE length(CAST(json AS BLOB))>16777216 OR NOT json_valid(json)) OR EXISTS(SELECT 1 FROM tasks WHERE length(CAST(json AS BLOB))>16777216 OR NOT json_valid(json)) OR (SELECT count(*) FROM tasks)>20000", [], |r| r.get(0)).map_err(|_| Unavailable)?;
    if unsupported {
        return Err(Unavailable);
    }
    let busy: bool = db.query_row(r#"SELECT
      EXISTS(SELECT 1 FROM app WHERE
        coalesce(json_extract(json,'$.busy'),0)<>0 OR
        json_extract(json,'$.runtime.status') IN ('running','starting','submitting','connecting','checking-permissions') OR
        coalesce(json_extract(json,'$.runtime.operationBusy'),0)<>0 OR
        coalesce(json_extract(json,'$.runtime.childrenBusy'),0)<>0 OR
        json_extract(json,'$.runtime.cleanup') IN ('pending','unconfirmed') OR
        coalesce(json_extract(json,'$.runtime.pending'),0)<>0) OR
      EXISTS(SELECT 1 FROM app, json_each(app.json,'$.tasks') AS task WHERE
        coalesce(json_extract(task.value,'$.runtimeBusy'),0)<>0 OR
        json_extract(task.value,'$.runtimeStatus') IN ('running','starting','submitting','connecting','checking-permissions')) OR
      EXISTS(SELECT 1 FROM tasks WHERE
        coalesce(json_extract(json,'$.goal.driver.armed'),0)<>0 OR
        (coalesce(json_array_length(json,'$.promptQueue'),0)>0 AND coalesce(json_extract(json,'$.queuePaused'),0)<>1) OR
        json_extract(json,'$.check.status') IN ('running','unknown') OR
        json_extract(json,'$.validationRun.status')='running')"#, [], |r| r.get(0)).map_err(|_| Unavailable)?;
    db.close().map_err(|_| Unavailable)?;
    clean(roots).map_err(|_| Busy)?;
    if busy {
        return Err(Busy);
    }
    if Instant::now() >= deadline {
        return Err(Unavailable);
    }
    Ok(BillingIdle {
        _lease: lease,
        _file: Some(file),
    })
}
