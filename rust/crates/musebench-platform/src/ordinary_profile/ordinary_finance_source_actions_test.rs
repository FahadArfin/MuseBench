#[test]
fn ordinary_finance_direct_reviewed_removal_and_clear_reopen_in_the_original_store() {
    use crate::protection::SecretPurpose;
    use ordinary_finance_owner::FinancePublicationError::Stale;
    use serde_json::json;
    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("direct-source-actions").unwrap()))
            .unwrap();
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let slot = roots.data_dir().join("finance/finance.bin");
    let mut ledger = json!({"version":1,"revision":4,"clientUserId":"fixture-client","config":null,"link":null,"budgets":{"USD:Food":1000},"items":[],"accounts":[],"transactions":[],"extension":{"value":"keep"}});
    for (id, code) in [("cash", "USD"), ("credit", "CAD")] {
        ledger["items"].as_array_mut().unwrap().push(json!({"id":id,"source":"csv","institution":id,"status":"imported","lastSync":"2026-11-01T13:45:12.000Z","error":null}));
        ledger["accounts"].as_array_mut().unwrap().push(json!({"id":format!("{id}.account"),"itemId":id,"name":id,"mask":"","type":"imported","currency":code,"balanceMinor":null,"balanceAt":null}));
        ledger["transactions"].as_array_mut().unwrap().push(json!({"id":format!("{id}.row"),"itemId":id,"accountId":format!("{id}.account"),"date":"2026-11-01","merchant":"Shop","amountMinor":125,"currency":code,"category":"Food","flow":"expense","pending":false}));
    }
    let save = |v: &serde_json::Value| {
        let bytes = original_envelope(v, SecretPurpose::Finance);
        fs::write(&slot, &bytes).unwrap();
        bytes
    };
    let initial = save(&ledger);
    let mut remove = json!({"operation":"removeSource","itemId":"cash","revision":4,"accountCount":1,"transactionCount":1});
    assert!(matches!(owner.direct(&remove, ""), Err(Stale)));
    let list = owner
        .direct(&json!({"operation":"sources"}), "")
        .unwrap()
        .unwrap();
    assert_eq!(
        list["sources"],
        json!([{"id":"cash","institution":"cash","currencies":["USD"],"accountCount":1,"transactionCount":1},{"id":"credit","institution":"credit","currencies":["CAD"],"accountCount":1,"transactionCount":1}])
    );
    assert!(
        owner
            .direct(&json!({"operation":"clearReview","revision":4}), "")
            .unwrap()
            .is_none()
    );
    let mut changed = ledger.clone();
    changed["extension"]["value"] = json!("external");
    save(&changed);
    assert!(matches!(owner.direct(&remove, ""), Err(Stale)));
    fs::write(&slot, &initial).unwrap();
    remove["transactionCount"] = json!(2);
    assert!(matches!(owner.direct(&remove, ""), Err(Stale)));
    assert_eq!(fs::read(&slot).unwrap(), initial);
    remove["transactionCount"] = json!(1);
    assert_eq!(
        owner.direct(&remove, "").unwrap().unwrap(),
        json!({"revision":5,"removed":list["sources"][0],"sourceCount":1,"accountCount":1,"transactionCount":1})
    );
    assert!(matches!(owner.direct(&remove, ""), Err(Stale)));
    ledger["revision"] = json!(5);
    for k in ["items", "accounts", "transactions"] {
        ledger[k].as_array_mut().unwrap().remove(0);
    }
    assert_eq!(finance_cold_read(&roots), ledger);
    drop(owner);
    ledger.as_object_mut().unwrap().remove("extension");
    let mut invalid = ledger.clone();
    invalid["transactions"][0]["accountId"] = json!("missing-account");
    save(&invalid);
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    assert!(
        owner
            .direct(&json!({"operation":"sources"}), "")
            .unwrap()
            .is_none()
    );
    drop(owner);
    let clean = save(&ledger);
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let open = json!({"operation":"clearReview","revision":5});
    let review = owner.direct(&open, "").unwrap().unwrap();
    let cancel = json!({"operation":"clearCancel","revision":5,"reviewId":review["reviewId"]});
    assert_eq!(
        owner.direct(&cancel, "").unwrap().unwrap()["cancelled"],
        true
    );
    assert!(matches!(owner.direct(&cancel, ""), Err(Stale)));
    let confirm = |mut review: serde_json::Value| {
        review["operation"] = json!("clearLocal");
        review
    };
    let mut mismatched = confirm(owner.direct(&open, "").unwrap().unwrap());
    mismatched["budgetCount"] = json!(0);
    assert!(matches!(owner.direct(&mismatched, ""), Err(Stale)));
    mismatched["budgetCount"] = json!(1);
    assert!(matches!(owner.direct(&mismatched, ""), Err(Stale)));
    assert_eq!(fs::read(&slot).unwrap(), clean);
    // Hold the authenticated original ciphertext readable but prevent the
    // atomic replacement. After the OS call, only a reopened owner can tell
    // which record was published; the confirmation cannot be replayed.
    use std::os::windows::fs::OpenOptionsExt;
    let interrupted = confirm(owner.direct(&open, "").unwrap().unwrap());
    let guard = fs::OpenOptions::new().read(true).share_mode(3).open(&slot).unwrap();
    assert!(matches!(owner.direct(&interrupted, ""),
        Err(ordinary_finance_owner::FinancePublicationError::Unknown)));
    drop(guard);
    assert_eq!(fs::read(&slot).unwrap(), clean);
    assert!(owner.direct(&open, "").is_err());
    drop(owner);
    assert_eq!(finance_cold_read(&roots), ledger);
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    assert!(matches!(owner.direct(&interrupted, ""), Err(Stale)));
    let confirmed = confirm(owner.direct(&open, "").unwrap().unwrap());
    let result = owner.direct(&confirmed, "").unwrap().unwrap();
    assert_eq!(result["reviewId"], confirmed["reviewId"]);
    assert_eq!(result["revision"], 6);
    assert_eq!(
        result["cleared"],
        json!({"sourceCount":1,"accountCount":1,"transactionCount":1,"budgetCount":1})
    );
    assert!(matches!(owner.direct(&confirmed, ""), Err(Stale)));
    let opened = finance_cold_read(&roots);
    assert_ne!(opened["clientUserId"], ledger["clientUserId"]);
    assert_eq!(
        opened,
        json!({"version":1,"revision":6,"clientUserId":opened["clientUserId"],"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}})
    );
}
