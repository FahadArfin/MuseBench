#[test]
fn native_finance_transfer_matches_original_local_export_and_archives_never_reconnect() {
    use crate::{
        ordinary_profile::OrdinaryFinanceWorkspace,
        protection::{seal_ordinary_record, ProtectedBytes, SecretProtector, SecretPurpose},
        storage::{
            prepare_local_migration_from_review, prepare_local_rollback,
            review_local_migration_source,
        },
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde_json::json;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    use zeroize::Zeroizing;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("finance-transfer-source").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    drop(ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap());
    let at = "2026-11-30T12:00:00.000Z";
    let record = json!({"version":1,"revision":8,"clientUserId":"source-only","config":{"clientId":"private-example","secret":"private-example","environment":"sandbox"},"link":{"token":"private-example","exchanging":true},"budgets":{"USD:Food":5000},
        "items":[{"id":"csv-x","source":"csv","institution":"Imported","status":"imported","lastSync":at,"error":null},{"id":"bank","source":"plaid","institution":"Saved Bank","lastSync":at,"cursor":"private-example","accessToken":"private-example","status":"connected","error":null}],
        "accounts":[{"id":"cash","itemId":"csv-x","name":"Imported","type":"imported","currency":"USD","mask":"","balanceMinor":null,"balanceAt":null},{"id":"bank:savings","itemId":"bank","name":"Savings","type":"depository","currency":"KWD","mask":"0001","balanceMinor":123456,"balanceAt":at,"future":"private-example"}],
        "transactions":[{"id":"bank:pending","itemId":"bank","accountId":"bank:savings","date":"2026-11-03","merchant":"Receipt","amountMinor":1234,"currency":"KWD","category":"Food","flow":"expense","pending":true,"future":"private-example"}],"future":"private-example"});
    let mut raw = Zeroizing::new(serde_json::to_vec(&record).unwrap());
    let original = seal_ordinary_record(&mut raw, SecretPurpose::Finance).unwrap();
    let ledger_path = roots.data_dir().join("finance/finance.bin");
    fs::write(&ledger_path, &original).unwrap();
    let mut workspace = OrdinaryFinanceWorkspace::open(profile).unwrap();
    let base = fixture.root.join("finance-transfer-output");
    fs::create_dir(&base).unwrap();
    let folder = crate::windows_services::FinanceExportFolder::for_fixture(&base).unwrap();
    let r = workspace.review_transfer(8, true).unwrap();
    assert!(workspace.export_transfer(&r, &folder, || false).is_err());
    assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
    assert!(workspace.review_transfer(7, true).is_err());
    for linked in [false, true] {
        let r = workspace.review_transfer(8, linked).unwrap();
        assert!(!r.summary().contains("private-example"));
        let name = workspace.export_transfer(&r, &folder, || true).unwrap();
        assert!(workspace.export_transfer(&r, &folder, || true).is_err());
        let source = base.join(&name);
        let stage_id = name.strip_prefix("MuseBench-Finance-").unwrap();
        let product = source
            .join("stages")
            .join(stage_id)
            .join("data/finance-local.mbfe");
        let bytes = fs::read(&product).unwrap();
        let size = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let sealed = ProtectedBytes::from_envelope(bytes[26..26 + size].to_vec());
        let key = SecretProtector::windows()
            .unprotect(SecretPurpose::Finance, &sealed)
            .unwrap();
        let script = r#"import assert from 'node:assert/strict';import fs from 'node:fs';import {createFinanceProtection} from './src/compat/finance-protection.mjs';import {localFinanceSelection} from './src/migration/local-finance-export.mjs';
        const {file,record,linked,key,sealed}=JSON.parse(fs.readFileSync(0,'utf8'));
        const protection=createFinanceProtection({request:async(method,input)=>{if(method==='openKey'&&input.sealed===sealed)return {key};throw Error('Unexpected operation');}});
        const v=JSON.parse(await protection.decrypt(fs.readFileSync(file)));assert.ok(!JSON.stringify(v).includes('private-example'));const expected=localFinanceSelection(record,linked);
        assert.notEqual(v.ledger.clientUserId,record.clientUserId);assert.match(v.ledger.clientUserId,/^[0-9a-f-]{36}$/);
        expected.clientUserId=v.ledger.clientUserId;assert.deepEqual(v.ledger,expected);
        if(linked){assert.equal(v.format,'musebench-local-finance-transfer-v2');assert.deepEqual(v.statements.items,[{id:'bank',institution:'Saved Bank',lastSync:record.items[1].lastSync}]);const {future,...a}=record.accounts[1],{future:f,...tx}=record.transactions[0];assert.deepEqual(v.statements.accounts,[a]);assert.deepEqual(v.statements.transactions,[tx]);}
        else{assert.equal(v.format,'musebench-local-finance-transfer-v1');assert.ok(!Object.hasOwn(v,'statements'));}"#;
        let mut child = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["--input-type=module", "-e", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let request=Zeroizing::new(serde_json::to_vec(&json!({"record":record,"linked":linked,"file":product,"key":STANDARD.encode(key.expose()),"sealed":STANDARD.encode(&bytes[26..26+size])})).unwrap());
        child.stdin.take().unwrap().write_all(&request).unwrap();
        assert!(
            child.wait().unwrap().success(),
            "original Finance reader and selection disagree"
        );
        let review = review_local_migration_source(&source).unwrap();
        assert_eq!(review.choices().len(), 1);
        let dest = if linked {
            "finance-transfer-linked"
        } else {
            "finance-transfer-local"
        };
        let path = fixture.root.join(dest);
        drop(fixture.create(dest).unwrap());
        let accepted = prepare_local_migration_from_review(review, &path)
            .unwrap()
            .commit(&["finance-local".into()])
            .unwrap();
        if linked {
            let migrated = crate::ordinary_profile::open_existing_migration_profile(&accepted.profile_path).unwrap();
            let mut next = OrdinaryFinanceWorkspace::open(migrated.profile.clone()).unwrap();
            assert!(next.review_transfer(8, true).is_err());
            let archival = next.review_archived_transfer(8).unwrap();
            assert!(archival.summary().contains("1 saved institution with 1 account and 1 transaction"));
            let copy = next.export_transfer(&archival, &folder, || true).unwrap();
            let transfer = review_local_migration_source(&base.join(copy)).unwrap();
            assert!(transfer.choices()[0]
                .detail
                .contains("disconnected statements"));
        }
        prepare_local_rollback(&path).unwrap().commit().unwrap();
    }
    assert_eq!(fs::read(ledger_path).unwrap(), original);
}
