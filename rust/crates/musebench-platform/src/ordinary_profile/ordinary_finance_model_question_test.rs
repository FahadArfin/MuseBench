#[test]
fn ordinary_finance_muse_review_matches_original_redacted_summary_and_fences_changes() {
    use crate::protection::SecretPurpose;
    use serde_json::json;
    use std::io::Write;
    use std::process::{Command, Stdio};
    let fixture=Fixture::new();let profile=Arc::new(fixture.create("finance-question-review").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let _owner=ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let rows:Vec<_>=["2026-09-02","2026-10-02","2026-11-02"].into_iter().map(|date|json!({"accountId":"private-account-identifier","date":date,"merchant":"Music Shop","amountMinor":1234,"currency":"USD","category":"Entertainment","flow":"expense","pending":false})).collect();
    let ledger=json!({"version":1,"revision":4,"clientUserId":"private-client-identifier","config":null,"link":null,"items":[{"source":"csv"}],"accounts":[{"id":"private-account-identifier","name":"Checking","type":"imported","currency":"USD","balanceMinor":null}],"transactions":rows,"budgets":{"USD:Entertainment":2000}});
    let slot=roots.data_dir().join("finance/finance.bin");fs::write(&slot,original_envelope(&ledger,SecretPurpose::Finance)).unwrap();
    let mut workspace=ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile.clone()).unwrap();
    let review=workspace.review_muse_question(4,"2026-11","USD","2026-11-30","  What changed?  ").unwrap();
    assert!(!review.prompt().contains("private-account-identifier"));
    assert!(!review.prompt().contains("private-client-identifier"));
    let script=r#"
      import {readFileSync} from 'node:fs';import {financeSummary} from './src/shared/finance-model.mjs';import {createFinanceQuestions} from './src/finance/questions.mjs';
      const ledger=JSON.parse(readFileSync(0,'utf8'));const summary=financeSummary(ledger,{month:'2026-11',currency:'USD',today:'2026-11-30'});for(const row of summary.recurring)delete row.accountId;
      let text='',notify;const runtime={snapshot:()=>({cleanup:'confirmed'}),subscribe:f=>{notify=f;return()=>{}},connect:async()=>{},disconnect:async()=>{},send:async p=>{text=p.text;queueMicrotask(()=>notify({status:'completed',messages:[{kind:'agentMessage',text:'fixture'}]}));}};
      const q=createFinanceQuestions({workspaceRoot:'synthetic',runtimeFactory:()=>runtime});await q.ask('  What changed?  ',summary);await q.close();process.stdout.write(text);
    "#;
    let mut child=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).args(["--input-type=module","-e",script]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(ledger.to_string().as_bytes()).unwrap();let output=child.wait_with_output().unwrap();assert!(output.status.success());
    assert_eq!(review.prompt(),std::str::from_utf8(&output.stdout).unwrap());
    review.revalidate().unwrap();let authorization=review.authorization().unwrap();assert!(authorization.current());assert!(review.authorization().is_err());
    let mut changed=ledger.clone();changed["revision"]=json!(5);
    assert!(fs::write(&slot,original_envelope(&changed,SecretPurpose::Finance)).is_err());
    drop(authorization);fs::write(&slot,original_envelope(&changed,SecretPurpose::Finance)).unwrap();assert!(review.revalidate().is_err());
    let empty_profile=Arc::new(fixture.create("finance-question-empty").unwrap());let mut empty=ordinary_finance_owner::OrdinaryFinanceWorkspace::open(empty_profile).unwrap();
    let review=empty.review_muse_question(0,"2026-11","USD","2026-11-30","How much did I spend?").unwrap();let auth=review.authorization().unwrap();assert!(auth.current());
    empty.configure_local(0,"synthetic-client","synthetic-secret","sandbox").unwrap();assert!(!auth.current());assert!(review.revalidate().is_err());
}
