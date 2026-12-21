#[test]
fn ordinary_finance_cold_overview_and_insights_match_original_service_on_same_encrypted_ledger() {
    use crate::protection::{seal_ordinary_record, ProtectedBytes, SecretProtector, SecretPurpose};
    use base64::{engine::general_purpose::STANDARD, Engine};
    use musebench_core::finance::ordinary_insights::Report;
    use serde_json::{json, Value};
    use std::io::Write;
    use std::process::{Command, Stdio};
    use zeroize::Zeroizing;
    let f = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(f.create("finance-insights").unwrap())).unwrap();
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let row = |date: &str, merchant: &str, amount: i64, flow: &str, pending: bool, code: &str| json!({"itemId":"statement","accountId":"cash","date":date,"merchant":merchant,"amountMinor":amount,"currency":code,"category":"Music","flow":flow,"pending":pending,"unknown":"opaque-fixture"});
    let data = json!({"version":1,"revision":12,"config":null,"link":null,"budgets":{"BHD:Music":5000,"BHD:Later":0,"USD:Other":12},"items":[{"id":"statement","source":"csv","status":"imported","institution":"Example statement","lastSync":"2026-11-30T12:00:00.000Z"}],"accounts":[
        {"id":"cash","itemId":"statement","type":"imported","name":"Account","mask":"0042","balanceAt":"2026-11-30T12:00:00.000Z","currency":"BHD","balanceMinor":13217},
        {"id":"pending","itemId":"statement","type":"imported","name":"Unknown","mask":"","balanceAt":null,"currency":"BHD","balanceMinor":null}],
        "transactions":[row("2026-09-03","Music",1250,"expense",false,"BHD"),row("2026-10-03","Music",1250,"expense",false,"BHD"),row("2026-11-03","Music",1250,"expense",false,"BHD"),
        row("2026-11-09","Shop",85,"expense",false,"BHD"),row("2026-11-09","Shop",85,"expense",false,"BHD"),row("2026-11-10","Refund",-20,"refund",false,"BHD"),
        row("2026-11-12","Transfer",7250,"transfer",false,"BHD"),row("2026-11-15","Pending",312,"expense",true,"BHD"),row("2026-11-17","FX",5050,"expense",false,"USD")]});
    let mut plain = Zeroizing::new(
        data.to_string()
            .replace("\"opaque-fixture\"", r#""\ud800""#)
            .into_bytes(),
    );
    let cipher = seal_ordinary_record(&mut plain, SecretPurpose::Finance).unwrap();
    fs::write(roots.data_dir().join("finance/finance.bin"), &cipher).unwrap();
    let len = u32::from_le_bytes(cipher[6..10].try_into().unwrap()) as usize;
    let sealed = ProtectedBytes::from_envelope(cipher[26..26 + len].to_vec());
    let key = SecretProtector::windows()
        .unprotect(SecretPurpose::Finance, &sealed)
        .unwrap();
    let mut requests = Vec::new();
    let mut reports = Vec::new();
    let mut direct_reports = Vec::new();
    let mut p = json!({"operation":"overview","revision":12,"month":"2026-11","currency":"BHD"});
    for topic in ["", "spending", "recurring", "duplicates", "balances"] {
        if !topic.is_empty() {
            p["operation"] = json!("question");
            p["topic"] = json!(topic);
        }
        let s = owner.cold_insights(&p, None, "2026-11-30", 3).unwrap();
        assert!(!s.is_null());
        let report = Report::new(&p, s, 3).unwrap();
        requests.push(json!({"p":p,"keys":report.plan()["amounts"]}));
        direct_reports.push(owner.direct(&p, "2026-11-30").unwrap().unwrap());
        reports.push(report);
    }
    let (data_dir, _) = roots.work_rehome_paths().unwrap();
    let script = r#"
      import {readFileSync} from 'node:fs';import {openOrdinaryFinance} from './src/compat/ordinary-finance-owner.mjs';
      import path from 'node:path';
      import {createFinanceStore} from './src/finance/store.mjs';
      import {createFinanceProtection} from './src/compat/finance-protection.mjs';
      import {formatMoney,formatOrdinaryMoney,financeSummary} from './src/shared/finance-model.mjs';
      const {dataDir,key,sealed,requests}=JSON.parse(readFileSync(0,'utf8'));
      const DateBase=Date;globalThis.Date=class extends DateBase{constructor(...args){super(...(args.length?args:['2026-11-30T12:00:00Z']));}};
      const keys={request:async(m,p)=>{if(m==='available')return {available:true};if(m==='openKey'&&p.sealed===sealed)return {key};throw Error('unexpected Finance key operation');}};
      const owner=await openOrdinaryFinance({dataDir,generation:'finance-insights-fixture',assertCurrent:async()=>{},publishFile:()=>{throw Error('read only');},keys});
      const data=(await createFinanceStore({dir:path.join(dataDir,'finance'),protection:createFinanceProtection(keys)})).read();
      const summary=financeSummary(data,{month:'2026-11',currency:'BHD',today:'2026-11-30'});
      const names=new Set([...summary.categories.map(c=>c.category),...Object.keys(data.budgets).filter(k=>k.startsWith('BHD:')).map(k=>k.slice(4))]);
      const budgetRows=[...names].map(category=>{
        const spentMinor=summary.categories.find(c=>c.category===category)?.amountMinor??0,target=data.budgets['BHD:'+category];
        return {category,spentMinor,targetPresent:target!==undefined,targetMinor:target??null,overageMinor:target!==undefined&&spentMinor>target?spentMinor-target:null};
      });
      const accountRows=data.items.flatMap(({id,source,institution,status,lastSync})=>data.accounts.filter(a=>a.itemId===id)
        .map(({id:accountId,name,mask,type,currency,balanceMinor,balanceAt})=>({source:{id,source,institution,status,lastSync},account:{id:accountId,name,mask,type,currency,balanceMinor,balanceAt}})));
      const results=[];
      for(const {p,keys} of requests){const format=p.operation==='overview'?formatOrdinaryMoney:formatMoney;
        results.push({original:await owner.request(p),formatted:Object.fromEntries(keys.map(k=>[k,format(Number(k),p.currency)]))});}
      const budget=await owner.request({operation:'budgetReview',revision:12,month:'2026-11',currency:'BHD',category:'Music'});
      const amounts=[];
      for (const code of ['USD','EUR','GBP','JPY','BHD','CAD','AUD','CHF','CNY','INR','KRW','UYW','XCG']) {
        const high=Array.from({length:64},(_,i)=>String(Number.MAX_SAFE_INTEGER-i));
        for (const key of ['0','-0','-1','999','123456789','-1000000000000','1000000000001','-9007199254740991',...high]) {
          const n=Number(key);amounts.push({code,key,exact:formatOrdinaryMoney(n,code),question:formatMoney(n,code)});
        }
      }
      const foreign=await owner.request({operation:'overview',revision:12,month:'2026-11',currency:'SEK'});
      await owner.close();process.stdout.write(JSON.stringify({results,budget,amounts,budgetRows,accountRows,foreign}));
    "#;
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input=Zeroizing::new(json!({"dataDir":data_dir,"key":STANDARD.encode(key.expose()),"sealed":STANDARD.encode(sealed.envelope()),"requests":requests}).to_string());
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let comparison: Value = serde_json::from_slice(&output.stdout).unwrap();
    let pairs = comparison["results"].as_array().unwrap();
    assert_eq!(pairs.len(), reports.len());
    for ((r, native), pair) in reports.into_iter().zip(direct_reports).zip(pairs) {
        assert_eq!(r.display(&pair["formatted"]).unwrap(), pair["original"]);
        assert_eq!(native, pair["original"]);
    }
    for row in comparison["amounts"].as_array().unwrap() {
        let currency = musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(
            row["code"].as_str().unwrap(),
        )
        .unwrap();
        let k = row["key"].as_str().unwrap();
        let amount: i64 = k.parse().unwrap();
        assert_eq!(
            currency.format(amount, k == "-0", false).unwrap(),
            row["exact"]
        );
        assert_eq!(
            currency.format(amount, k == "-0", true).unwrap(),
            row["question"]
        );
    }
    let mut workspace =
        ordinary_finance_owner::OrdinaryFinanceWorkspace::open(roots.profile.clone()).unwrap();
    let dashboard = workspace
        .reader()
        .dashboard("2026-11", "BHD", "2026-11-30")
        .unwrap()
        .unwrap();
    assert_eq!(dashboard["state"]["currencies"], json!(["BHD", "USD"]));
    assert_eq!(dashboard["overview"], comparison["results"][0]["original"]);
    assert_eq!(
        workspace.reader().account_page(12, 0).unwrap().unwrap()["rows"],
        comparison["accountRows"]
    );
    assert_eq!(
        workspace
            .reader()
            .budget_page(12, "2026-11", "BHD", "2026-11-30", 0)
            .unwrap()
            .unwrap()["rows"],
        comparison["budgetRows"]
    );
    assert!(matches!(
        workspace.reader().account_page(11, 0),
        Err(ordinary_finance_owner::FinancePublicationError::Stale)
    ));
    for (i, topic) in ["spending", "recurring", "duplicates", "balances"]
        .iter()
        .enumerate()
    {
        let answer = workspace
            .reader()
            .question(12, "2026-11", "BHD", topic, "2026-11-30")
            .unwrap()
            .unwrap();
        assert_eq!(answer, pairs[i + 1]["original"]);
    }
    assert!(workspace
        .reader()
        .question(12, "2026-11", "BHD", "unreviewed", "2026-11-30")
        .is_err());
    let mut budget = json!({"operation":"budgetReview","revision":12,"month":"2026-11","currency":"BHD","category":"Music"});
    assert_eq!(
        owner.direct(&budget, "2026-11-30").unwrap().unwrap(),
        comparison["budget"]
    );
    budget["operation"] = json!("budgetSet");
    budget["amount"] = json!("7.120");
    budget["expectedMinor"] = json!(5000);
    let review = workspace
        .budget_review(12, "2026-11", "BHD", "Music", "7.120", "2026-11-30")
        .unwrap()
        .unwrap();
    assert_eq!(review["current"], comparison["budget"]);
    assert_eq!(review["amountMinor"], 7120);
    let mut tampered = review.clone();
    tampered["amount"] = json!("9.000");
    assert!(workspace.budget_set(&tampered, "2026-11-30").is_err());
    assert!(workspace.budget_set(&review, "2026-11-30").is_err());
    let review = workspace
        .budget_review(12, "2026-11", "BHD", "Music", "7.120", "2026-11-30")
        .unwrap()
        .unwrap();
    let saved = workspace
        .budget_set(&review, "2026-11-30")
        .unwrap()
        .unwrap();
    assert!(workspace.budget_set(&review, "2026-11-30").is_err());
    assert_eq!(
        saved,
        json!({"revision":13,"month":"2026-11","currency":"BHD","category":"Music","amountMinor":7120,"formattedAmount":"BHD\u{a0}7.120"})
    );
    assert!(matches!(
        owner.direct(&budget, "2026-11-30"),
        Err(ordinary_finance_owner::FinancePublicationError::Stale)
    ));
    let readback = finance_cold_read_text(&roots);
    assert!(readback.contains(r#""\ud800""#));
    assert!(readback.contains(r#""BHD:Music":7120"#));
    let profile = roots.profile.clone();
    let mut reader = ordinary_finance_owner::OrdinaryFinanceReader::open(profile).unwrap();
    assert_eq!(reader.state().unwrap()["revision"], 13);
    let mut expected = pairs[0]["original"].clone();
    expected["revision"] = json!(13);
    assert_eq!(
        reader
            .overview(13, "2026-11", "BHD", "2026-11-30")
            .unwrap()
            .unwrap(),
        expected
    );
    let mut foreign = comparison["foreign"].clone();
    foreign["revision"] = json!(13);
    assert_eq!(
        reader
            .overview(13, "2026-11", "SEK", "2026-11-30")
            .unwrap()
            .unwrap(),
        foreign
    );
    let mut empty = ordinary_finance_owner::OrdinaryFinanceReader::open(Arc::new(
        f.create("finance-browse-empty").unwrap(),
    ))
    .unwrap();
    assert_eq!(empty.state().unwrap()["transactionCount"], 0);
    assert_eq!(
        empty
            .overview(0, "2026-11", "USD", "2026-11-30")
            .unwrap()
            .unwrap()["formatted"]["income"],
        "-$0.00"
    );
}

#[test]
fn ordinary_finance_cold_accounts_bind_the_full_ledger_and_handoff_to_the_original_reader() {
    use crate::protection::SecretPurpose;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(f.create("native-finance-state").unwrap())).unwrap();
    let slot = roots.data_dir().join("finance/finance.bin");
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let empty = json!({"revision":0,"accounts":[],"transactionCount":0});
    assert_eq!(owner.cold_state(None).unwrap(), empty);
    let mut legacy = json!({"version":1,"revision":7,"config":null,"link":null,"budgets":{},"items":[{"source":"csv"}],
        "transactions":[{"opaque":{"decimal":1,"text":"🔒"}}],"accounts":[{"id":"acct","type":"imported","name":"Checking","currency":"BHD","balanceMinor":762}]});
    let first = original_envelope(&legacy, SecretPurpose::Finance);
    fs::write(&slot, &first).unwrap();
    assert!(matches!(
        owner.cold_state(None),
        Err(ordinary_finance_owner::FinancePublicationError::Stale)
    ));
    drop(owner);
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots).unwrap();
    let expected = json!({"revision":7,"transactionCount":1,"accounts":[{"id":"acct","name":"Checking","currency":"BHD"}]});
    assert_eq!(owner.cold_state(None).unwrap(), expected);
    let duplicate = original_envelope(&legacy, SecretPurpose::Finance);
    assert_ne!(first, duplicate);
    fs::write(&slot, &duplicate).unwrap();
    assert_eq!(owner.cold_state(None).unwrap(), expected);
    legacy["transactions"][0]["opaque"]["decimal"] = json!(2);
    let changed = original_envelope(&legacy, SecretPurpose::Finance);
    fs::write(&slot, &changed).unwrap();
    let digest = Some(Sha256::digest(&changed).into());
    assert!(matches!(
        owner.take_cold_basis(digest),
        Err(ordinary_finance_owner::FinancePublicationError::Stale)
    ));
    assert!(owner.cold_state(None).is_err());
    fs::write(&slot, &duplicate).unwrap();
    let digest = Some(Sha256::digest(&duplicate).into());
    owner.take_cold_basis(digest).unwrap();
    assert!(owner.take_cold_basis(digest).is_err());
    assert_eq!(owner.cold_state(Some(digest)).unwrap(), expected);
    assert!(owner.cold_state(Some(Some([9; 32]))).is_err());
}

#[test]
fn ordinary_finance_offline_provider_dashboard_matches_original_and_keeps_secrets_on_disk() {
    use crate::protection::SecretPurpose;
    use sha2::Digest;
    use serde_json::{json, Value};
    use std::io::Write;
    use std::process::{Command, Stdio};
    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("offline-finance-display").unwrap()))
            .unwrap();
    let mut workspace =
        ordinary_finance_owner::OrdinaryFinanceWorkspace::open(roots.profile.clone()).unwrap();
    let owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let dir = roots.data_dir().join("finance/finance.bin");
    let at = "2026-11-30T12:00:00.000Z";
    let mut data = json!({"version":1,"revision":8,"clientUserId":"private-fixture-id","config":{"environment":"sandbox","clientId":"private-fixture-client","secret":"private-fixture-secret"},"link":null,
        "items":[{"id":"i1","source":"plaid","status":"preparing","institution":"Example credit union","accessToken":"private-fixture-token","cursor":"private-fixture-cursor","error":"private-fixture-error","lastSync":at}],
        "accounts":[{"id":"i1:checking","itemId":"i1","type":"depository","mask":"0042","name":"Checking","currency":"USD","balanceMinor":12900,"balanceAt":at},{"id":"i1:credit","itemId":"i1","type":"credit","mask":"","name":"Credit","currency":"USD","balanceMinor":900,"balanceAt":at}],
        "transactions":[],"budgets":{"USD:Music":1100,"USD:Future":0}});
    let rows:Vec<_>=[("2026-09-02",600,false),("2026-10-02",600,false),("2026-11-02",600,false),("2026-11-02",600,false),("2026-11-04",800,true)].into_iter().enumerate().map(|(i,(date,amount,pending))|
        json!({"id":format!("i1:t{i}"),"itemId":"i1","accountId":"i1:checking","flow":"expense","date":date,"merchant":"Records","category":"Music","amountMinor":amount,"currency":"USD","pending":pending})).collect();
    data["transactions"] = json!(rows);
    let account_id = format!("i1:{}", "x".repeat(250));
    data["accounts"][0]["id"] = json!(account_id);
    for row in data["transactions"].as_array_mut().unwrap() {
        row["accountId"] = json!(account_id);
    }
    data["opaque"]=json!({"unknown":"unpaired-fixture"});
    let exact_record=|value:&Value|value.to_string().replace("\"unpaired-fixture\"",r#""\ud800""#);
    let protected=|value:&Value|original_envelope_text(&exact_record(value),SecretPurpose::Finance);
    let ciphertext=protected(&data);
    fs::write(&dir, &ciphertext).unwrap();
    // Read these exact bytes through the existing JS decryptor/store and
    // render its public state/model with network operations replaced by traps.
    let raw = finance_cold_read_text(&roots);
    let script = r#"
      import {readFileSync} from 'node:fs';import {createFinanceService} from './src/finance/service.mjs';
      import {financeSummary,financeQuestion,formatMoney} from './src/shared/finance-model.mjs';
      const record=JSON.parse(readFileSync(0,'utf8')),denied=()=>{throw Error('Unexpected write or provider call')};
      const service=createFinanceService({store:{available:true,read:()=>record,write:denied},clientFactory:denied,openExternal:denied});
      const snapshot=service.snapshot(),summary=financeSummary(snapshot,{month:'2026-11',currency:'USD',today:'2026-11-30'});
      const rows=snapshot.transactions.filter(t=>t.currency==='USD'&&t.date.startsWith('2026-11')).sort((a,b)=>b.date.localeCompare(a.date)).map(t=>({...t,formattedAmount:(t.amountMinor<0?'+':'−')+formatMoney(Math.abs(t.amountMinor),t.currency)}));
      for(const r of rows)delete r.itemId;
      const answers=Object.fromEntries(['recurring','duplicates','balances','spending'].map(q=>[q,financeQuestion(q,summary)]));
      await service.close();
      const {createHash}=await import('node:crypto'),post=[];
      const originalWrites=createFinanceService({store:{available:true,read:()=>record,write:async value=>{post.push(createHash('sha256').update(JSON.stringify(value)).digest('hex'));}},clientFactory:denied,openExternal:denied,now:()=>new Date('2026-11-30T12:00:00.000Z')});
      await originalWrites.command({type:'budget',currency:'USD',category:'Music',amountMinor:2300});
      const csv='Date,Description,Amount\n2026-11-30,A,1',opts={currency:'USD',positive:'expense',accountName:'Other'};
      const preview=originalWrites.previewCsv(csv,opts,'Pasted transactions.csv');
      await originalWrites.command({type:'importCommit',id:preview.id});
      const csvId=originalWrites.snapshot().items.find(r=>r.source==='csv').id;
      await originalWrites.command({type:'unlink',itemId:csvId});await originalWrites.close();
      process.stdout.write(JSON.stringify({rows,answers,summary,post,csvId}));
    "#;
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(raw.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let original: Value = serde_json::from_slice(&out.stdout).unwrap();
    // Open after source was written. An already-open truly empty profile must
    // continue to reject an external owner appearing under it.
    drop(workspace);
    workspace =
        ordinary_finance_owner::OrdinaryFinanceWorkspace::open(roots.profile.clone()).unwrap();
    let read = workspace.reader();
    let dashboard = read
        .dashboard("2026-11", "USD", "2026-11-30")
        .unwrap()
        .unwrap();
    assert_eq!(dashboard["state"]["savedProvider"], true);
    assert_eq!(dashboard["state"]["preparingCount"], 1);
    for key in ["netWorth", "spending", "pending", "transactionCount"] {
        assert_eq!(dashboard["overview"][key], original["summary"][key]);
    }
    let accounts = read.account_page(8, 0).unwrap().unwrap();
    assert_eq!(accounts["rows"][0]["account"]["mask"], "0042");
    assert_eq!(accounts["rows"][1]["account"]["balanceMinor"], 900);
    let filter = json!({"month":"2026-11","currency":"USD","flow":"","accountId":"","query":""});
    let request = json!({"operation":"transactions","filter":filter,"revision":8});
    let page = read.monthly_transactions(&request, 0).unwrap().unwrap();
    assert_eq!(page["rows"], original["rows"]);
    let mut narrowed = request.clone();
    narrowed["filter"]["accountId"] = json!(account_id);
    assert_eq!(
        read.monthly_transactions(&narrowed, 0).unwrap().unwrap()["rows"],
        original["rows"]
    );
    narrowed["filter"]["query"] = json!("long search".repeat(35));
    assert_eq!(
        read.monthly_transactions(&narrowed, 0).unwrap().unwrap()["total"],
        0
    );
    let budgets = read
        .budget_page(8, "2026-11", "USD", "2026-11-30", 0)
        .unwrap()
        .unwrap();
    assert_eq!(budgets["rows"][0]["spentMinor"], 1200);
    assert_eq!(budgets["rows"][0]["overageMinor"], 100);
    for topic in ["recurring", "duplicates", "balances", "spending"] {
        let answer = read
            .question(8, "2026-11", "USD", topic, "2026-11-30")
            .unwrap()
            .unwrap();
        assert_eq!(answer["answer"], original["answers"][topic]);
        if matches!(topic, "recurring" | "duplicates") {
            let page = read
                .report_page(8, "2026-11", "USD", "2026-11-30", topic, 0)
                .unwrap()
                .unwrap();
            assert_eq!(page["answer"], original["answers"][topic]);
        }
    }
    assert!(!json!([dashboard, accounts, page, budgets])
        .to_string()
        .contains("private-fixture"));
    assert!(workspace.source_action(&json!({"operation":"clearReview","revision":8})).is_err());
    assert!(workspace.configure_local(8,"fixture-client","fixture-secret","sandbox").is_err());
    assert!(fs::read(&dir).unwrap()==ciphertext);
    fs::write(&dir, protected(&data)).unwrap();
    assert!(workspace.reader().account_page(8,0).unwrap().is_some());
    let post_digest=||{
        use sha2::{Digest,Sha256};
        format!("{:x}",Sha256::digest(finance_cold_read_text(&roots).as_bytes()))
    };
    let budget=workspace.budget_review(8,"2026-11","USD","Music","23","2026-11-30").unwrap().unwrap();
    assert_eq!(budget["current"]["budgetMinor"],1100);
    assert_eq!(workspace.budget_set(&budget,"2026-11-30").unwrap().unwrap()["revision"],9);
    assert!(workspace.budget_set(&budget,"2026-11-30").is_err());
    assert_eq!(json!(post_digest()),original["post"][0]);
    let paste=json!({"operation":"preview","text":"Date,Description,Amount\n2026-11-30,A,1","positive":"expense","currency":"USD","accountName":"Other"});
    let review=workspace.csv_action(&paste,None,at).unwrap().unwrap();
    let commit=json!({"operation":"commit","revision":9,"previewId":review["preview"]["id"]});
    assert_eq!(workspace.csv_action(&commit,None,at).unwrap().unwrap()["added"],1);
    assert!(workspace.csv_action(&commit,None,at).is_err());
    let with_source = finance_cold_read_text(&roots);
    assert_eq!(json!(format!("{:x}",sha2::Sha256::digest(with_source.as_bytes()))),original["post"][1]);
    let listing=workspace.source_action(&json!({"operation":"sources"})).unwrap().unwrap();
    assert_eq!(listing["sources"].as_array().unwrap().len(),1);
    let remove=json!({"operation":"removeSource","revision":10,"itemId":original["csvId"],"accountCount":1,"transactionCount":1});
    let mut forged=remove.clone();
    forged["itemId"]=json!("i1");
    assert!(workspace.source_action(&forged).is_err());
    workspace.source_action(&json!({"operation":"sources"})).unwrap();
    assert_eq!(workspace.source_action(&remove).unwrap().unwrap()["removed"]["id"],original["csvId"]);
    assert!(workspace.source_action(&remove).is_err());
    assert_eq!(json!(post_digest()),original["post"][2]);
    let pending=workspace.budget_review(11,"2026-11","USD","Music","25","2026-11-30").unwrap().unwrap();
    data["revision"]=json!(11);
    data["budgets"]["USD:Music"]=json!(2300);
    data["items"][0]["cursor"]=json!("private-fixture-changed");
    let changed=protected(&data);
    fs::write(&dir,&changed).unwrap();
    assert!(matches!(workspace.budget_set(&pending,"2026-11-30"),Err(ordinary_finance_owner::FinancePublicationError::Stale)));
    assert!(matches!(workspace.reader().account_page(11,0),Err(ordinary_finance_owner::FinancePublicationError::Stale)));
    assert!(fs::read(&dir).unwrap()==changed);

    // An unfinished exchange keeps all of its private recovery data through
    // ordinary budget edits and forbids even a previously listed CSV unlink.
    drop(workspace);
    let link = json!({"token":"private-fixture-link","url":"https://example.invalid/fixture","expiresAt":at,"itemId":null,"done":["private-fixture-done"],"exchanging":true});
    let with_link = with_source.replace("\"link\":null", &format!("\"link\":{link}"));
    assert!(with_link != with_source);
    let protected = original_envelope_text(&with_link, SecretPurpose::Finance);
    fs::write(&dir, &protected).unwrap();
    let mut active = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(roots.profile.clone()).unwrap();
    let page = active.reader().dashboard("2026-11","USD","2026-11-30").unwrap().unwrap();
    assert_eq!(page["state"]["linkUncertain"], true);
    assert!(!page.to_string().contains("private-fixture"));
    active.source_action(&json!({"operation":"sources"})).unwrap();
    assert!(active.source_action(&remove).is_err());
    assert!(fs::read(&dir).unwrap() == protected);
    let review = active.budget_review(10,"2026-11","USD","Music","26","2026-11-30").unwrap().unwrap();
    active.budget_set(&review,"2026-11-30").unwrap().unwrap();
    let expected=with_link.replace("\"revision\":10", "\"revision\":11").replace("\"USD:Music\":2300", "\"USD:Music\":2600");
    assert!(expected == finance_cold_read_text(&roots));
    drop(owner);
}

#[test]
fn ordinary_finance_budget_publishes_compatible_bytes_and_preserves_every_other_field() {
    use crate::protection::SecretPurpose;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("budget-mutation").unwrap())).unwrap();
    let dir = roots.data_dir().join("finance");
    let slot = dir.join("finance.bin");
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let mut params = json!({"operation":"budgetSet","revision":0,"month":"2026-12","currency":"BHD","category":"Travel","amount":"4.125","expectedMinor":null});
    let receipt = owner.set_budget(&params, None, 3).unwrap();
    assert_eq!(receipt["amountMinor"], 4125);
    assert_eq!(receipt["revision"], 1);
    let seeded = json!({"version":1,"revision":7,"clientUserId":"retained-original","config":null,"link":null,
        "items":[{"source":"csv","original":true}],"accounts":[{"type":"imported","unknown":[1,2]}],
        "transactions":[{"unrelated":"🍵","amountMinor":901}],"future":{"old":[null,{"𝌆":"keep"}]},
        "budgets":{"BHD:Travel":1200,"USD:Books":456}});
    let before = original_envelope(&seeded, SecretPurpose::Finance);
    fs::write(&slot, &before).unwrap();
    let hash: [u8; 32] = Sha256::digest(&before).into();
    params["revision"] = json!(7);
    assert!(matches!(
        owner.set_budget(&params, Some(hash), 3),
        Err(ordinary_finance_owner::FinancePublicationError::Stale)
    ));
    params["expectedMinor"] = json!(1200);
    assert!(owner.set_budget(&params, Some([0; 32]), 3).is_err());
    assert_eq!(fs::read(&slot).unwrap(), before);
    let receipt = owner.set_budget(&params, Some(hash), 3).unwrap();
    let after = fs::read(&slot).unwrap();
    assert_ne!(before, after);
    assert_eq!(receipt["revision"], 8);
    assert_eq!(receipt["sha256"], format!("{:x}", Sha256::digest(&after)));
    drop(owner);

    let actual = finance_cold_read(&roots);
    let mut expected = seeded;
    expected["revision"] = json!(8);
    expected["budgets"]["BHD:Travel"] = json!(4125);
    assert_eq!(actual, expected);
    let mut reopened = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots).unwrap();
    assert!(reopened.set_budget(&params, Some(hash), 3).is_err());
    assert_eq!(fs::read(&slot).unwrap(), after);
}

#[test]
fn ordinary_finance_reads_original_ciphertext_and_rejects_changed_records() {
    use serde_json::json;
    use sha2::{Digest, Sha256};

    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("finance-summary").unwrap())).unwrap();
    let slot = roots.data_dir().join("finance/finance.bin");
    let owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let mut params =
        json!({"operation":"overview","revision":0,"month":"2026-11","currency":"USD"});
    let today = "2026-11-30";
    assert_eq!(
        owner.summary(&params, None, today, 2).unwrap()["transactionCount"],
        0
    );

    let transactions: Vec<_> = (0..12).map(|n| json!({"accountId":"csv-local","date":"2026-11-01","merchant":"Sample","currency":"USD","category":format!("Category {n}"),"flow":"expense","amountMinor":100+n,"pending":false})).collect();
    let ledger = json!({"version":1,"revision":2,"config":null,"link":null,"items":[{"source":"csv"}],"accounts":[{"type":"imported","currency":"USD","balanceMinor":null}],"transactions":transactions,"budgets":{}});
    let mut ciphertext = original_envelope(&ledger, crate::protection::SecretPurpose::Finance);
    fs::write(&slot, &ciphertext).unwrap();
    let hash: [u8; 32] = Sha256::digest(&ciphertext).into();
    assert!(owner.summary(&params, Some(hash), today, 2).is_err());
    params["revision"] = json!(2);
    let summary = owner.summary(&params, Some(hash), today, 2).unwrap();
    assert_eq!(summary["spending"], 1266);
    assert_eq!(summary["categoryCount"], 12);
    assert_eq!(summary["categories"].as_array().unwrap().len(), 10);
    params["operation"] = json!("budgetReview");
    params["category"] = json!("Category 0");
    assert_eq!(
        owner.summary(&params, Some(hash), today, 2).unwrap()["categories"][0]["amountMinor"],
        100
    );
    params["operation"] = json!("question");
    params["topic"] = json!("duplicates");
    assert_eq!(
        owner.summary(&params, Some(hash), today, 2).unwrap()["possibleDuplicates"],
        json!([])
    );
    *ciphertext.last_mut().unwrap() ^= 1;
    fs::write(&slot, &ciphertext).unwrap();
    assert!(owner.summary(&params, Some(hash), today, 2).is_err());
    assert!(owner
        .summary(&params, Some(Sha256::digest(&ciphertext).into()), today, 2)
        .is_err());
    drop(owner);
    *ciphertext.last_mut().unwrap() ^= 1;
    fs::write(&slot, &ciphertext).unwrap();
    fs::hard_link(&slot, slot.with_file_name("fixture-alias.bin")).unwrap();
    let reopened = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots).unwrap();
    assert!(reopened.summary(&params, Some(hash), today, 2).is_err());
}

fn finance_cold_read(roots: &OrdinarySourceRoots) -> serde_json::Value {
    serde_json::from_str(&finance_cold_read_text(roots)).unwrap()
}

fn finance_cold_read_text(roots: &OrdinarySourceRoots) -> String {
    use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
    use base64::{engine::general_purpose::STANDARD, Engine};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    // Open Rust's artifact via the original Finance store and service.
    let script = r#"
      import {createFinanceStore} from './src/finance/store.mjs';
      import {createFinanceService} from './src/finance/service.mjs';
      import {createFinanceProtection} from './src/compat/finance-protection.mjs';
      import {createInterface} from 'node:readline';
      const input=createInterface({input:process.stdin}),lines=input[Symbol.asyncIterator]();
      const dir=JSON.parse((await lines.next()).value),protection=createFinanceProtection({request:async(method,params)=>{
        if(method==='available')return {available:true};
        if(method!=='openKey')throw Error('unexpected key operation');
        process.stdout.write(params.sealed+'\n');return {key:(await lines.next()).value};
      }});
      const store=await createFinanceStore({dir,protection}),service=createFinanceService({store});
      if(service.snapshot().revision!==store.read().revision)throw Error('Original service revision mismatch.');
      process.stdout.write(JSON.stringify(store.read())+'\n');await service.close();input.close();
    "#;
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let (drive_dir, _) = roots.work_rehome_paths().unwrap();
    let node_dir = Path::new(&drive_dir).join("finance");
    writeln!(input, "{}", serde_json::to_string(&node_dir).unwrap()).unwrap();
    let wrapped =
        ProtectedBytes::from_envelope(STANDARD.decode(output.next().unwrap().unwrap()).unwrap());
    let key = SecretProtector::windows()
        .unprotect(SecretPurpose::Finance, &wrapped)
        .unwrap();
    writeln!(input, "{}", STANDARD.encode(key.expose())).unwrap();
    drop(input);
    let actual = output.next().unwrap().unwrap();
    assert!(child.wait().unwrap().success());
    actual
}

#[test]
fn ordinary_finance_import_commits_full_original_mapped_csv_and_preserves_legacy_utf16() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde_json::{json, value::RawValue, Value};
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(f.create("finance-import").unwrap())).unwrap();
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let slot = roots.data_dir().join("finance/finance.bin");
    let original = json!({"version":1,"revision":7,"clientUserId":"kept","config":null,"link":null,"budgets":{"BHD:Other":321},"items":[],"accounts":[],"transactions":[],"opaque":[1,2]});
    let before = original_envelope(&original, crate::protection::SecretPurpose::Finance);
    fs::write(&slot, &before).unwrap();
    let original_digest: [u8; 32] = Sha256::digest(&before).into();
    let script = r#"
      import {createFinanceService} from './src/finance/service.mjs';
      import {createHash} from 'node:crypto';
      const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
      const columns={date:'Posted',description:'Payee',amount:'Debit',category:'',type:''};
      const row='2026-11-02,'+'x'.repeat(179)+'🧪,1.234';
      const csv=['Posted,Payee,Debit',row,row,...Array.from({length:218},(_,i)=>'2026-11-03,İ Café '+i+' ΑΣ,'+(i===0?'-0.000':'0.005'))].join('\n');
      let capture,state;
      const service=createFinanceService({store:{available:true,read:()=>null,write:async v=>{state=v;}},now:()=>new Date('2026-11-30T10:30:00.123Z')});
      const preview=service.previewCsv(csv,{columns,accountName:'Local comparison',currency:'BHD',positive:'expense'},'input.csv',v=>{capture=Buffer.from(JSON.stringify(v));});
      await service.command({type:'importCommit',id:preview.id});await service.close();
      const rows=state.transactions,order=[...rows.keys()].sort((i,j)=>rows[j].date.localeCompare(rows[i].date,'en')||rows[i].id.localeCompare(rows[j].id,'en'));
      const queries=['','i\u0307 café','ας '+rows[2].category,'\ufffd','x'.repeat(10)];
      const pages=queries.map(query=>({query,slots:order.filter(i=>(rows[i].merchant+' '+rows[i].category).toLowerCase().includes(query.toLowerCase()))}));
      const visible=i=>{const {itemId,...r}=rows[i];return {...r,merchant:r.merchant.toWellFormed(),category:r.category.toWellFormed()};};
      const {formatOrdinaryMoney,formatMoney}=await import('./src/shared/finance-model.mjs');
      const defaultOrder=[...rows.keys()].sort((i,j)=>rows[j].date.localeCompare(rows[i].date)||rows[i].id.localeCompare(rows[j].id));
      const persisted=JSON.parse(JSON.stringify(rows));
      const direct=defaultOrder.slice(0,50).map(i=>({...visible(i),formattedAmount:formatOrdinaryMoney(persisted[i].amountMinor,rows[i].currency)}));
      const monthlyQueries=['','i\u0307 café','x'.repeat(10)];
      const monthly=monthlyQueries.map(query=>{
        const accountId=rows[0].accountId;
        const selected=rows.filter(t=>t.currency==='BHD'&&t.date.startsWith('2026-11')&&t.accountId===accountId&&`${t.merchant} ${t.category}`.toLowerCase().includes(query.toLowerCase())).sort((a,b)=>b.date.localeCompare(a.date));
        return {query,accountId,rows:selected.map(t=>{const {itemId,...r}=t;return {...r,merchant:r.merchant.toWellFormed(),category:r.category.toWellFormed(),formattedAmount:(t.amountMinor<0?'+':'−')+formatMoney(Math.abs(t.amountMinor),t.currency)};})};
      });
      const currencyCases=[];
      for(const [code,amount] of [['UYW','12.0007'],['XCG','12.03'],['AAZ','0.01']]){
        let captured;
        const example=createFinanceService({store:{available:true,read:()=>null,write:async()=>{}}});
        const csv='Date,Description,Amount\n2026-11-08,Local currency,'+amount;
        example.previewCsv(csv,{accountName:'Currency comparison',currency:code,positive:'expense'},'input.csv',v=>{captured=v;});
        currencyCases.push({code,csv,row:captured.rows[0],formattedAmount:formatOrdinaryMoney(captured.rows[0].amountMinor,code)});
        await example.close();
      }
      console.log(JSON.stringify({csv,pages,direct,monthly,currencyCases,locale:new Intl.Collator().resolvedOptions().locale,activity:order.slice(0,50).map(visible),cut:pages.at(-1).slots.map(visible),data:capture.toString('base64'),rowsSha256:hash(JSON.stringify(state.transactions)),proof:{id:preview.id,revision:7,columns,rows:preview.rows,added:preview.added,duplicates:preview.duplicates,bytes:capture.length,sha256:hash(capture)}}));
    "#;
    let output = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let fixture: Value = serde_json::from_slice(&output.stdout).unwrap();
    let raw = STANDARD.decode(fixture["data"].as_str().unwrap()).unwrap();
    assert!(raw.len() > 32768 && raw.windows(6).any(|s| s == br"\ud83e"));
    let mut proof = fixture["proof"].clone();
    let mut p = json!({"operation":"commit","previewId":proof["id"],"revision":7,"columns":proof["columns"]});
    let at = "2026-11-30T10:30:00.123Z";
    // The normal saved workspace receives the original chosen UTF-8 bytes,
    // their held-file digest and an explicit user confirmation.
    let profile = Arc::new(f.create("direct-finance-csv").unwrap());
    let direct_roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let mut direct = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile).unwrap();
    let csv = format!("\u{feff}\u{feff}{}", fixture["csv"].as_str().unwrap());
    let mut select = json!({"operation":"filePreview","revision":0,"columns":proof["columns"],"name":"source.csv","bytes":csv.len(),"sha256":format!("{:x}",Sha256::digest(csv.as_bytes())),"accountName":"Local comparison","currency":"BHD","positive":"expense"});
    assert!(direct
        .csv_action(&select, Some(csv.trim_start_matches('\u{feff}')), at)
        .is_err());
    let chosen = direct.csv_action(&select, Some(&csv), at).unwrap().unwrap();
    assert_eq!(chosen["preview"]["rows"], 220);
    assert_eq!(
        chosen["preview"]["sample"][2]["formattedAmount"],
        "-BHD\u{a0}0.000"
    );
    let mut commit = json!({"operation":"commit","previewId":chosen["preview"]["id"],"revision":0,"columns":proof["columns"]});
    assert_eq!(
        direct.csv_action(&commit, None, at).unwrap().unwrap(),
        json!({"revision":1,"transactionCount":220,"added":220,"duplicates":0})
    );
    assert!(direct.csv_action(&commit, None, at).is_err());
    let confirmed = finance_cold_read_text(&direct_roots);
    let members: std::collections::BTreeMap<&str, &RawValue> =
        serde_json::from_str(&confirmed).unwrap();
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(members["transactions"].get().as_bytes())
        ),
        fixture["rowsSha256"]
    );
    select["revision"] = json!(1);
    let repeated = direct.csv_action(&select, Some(&csv), at).unwrap().unwrap();
    assert_eq!(repeated["preview"]["duplicates"], 220);
    commit["previewId"] = repeated["preview"]["id"].clone();
    commit["revision"] = json!(1);
    direct.discard_csv();
    assert!(direct.csv_action(&commit, None, at).is_err());
    let pasted = json!({"operation":"preview","text":fixture["csv"],"columns":proof["columns"],"accountName":"Local comparison","currency":"BHD","positive":"expense"});
    commit["previewId"] =
        direct.csv_action(&pasted, None, at).unwrap().unwrap()["preview"]["id"].clone();
    assert_eq!(
        direct.csv_action(&commit, None, at).unwrap().unwrap()["added"],
        0
    );
    let mut params = json!({"operation":"transactions","revision":2});
    let initial = direct.reader().activity(&params).unwrap();
    if fixture["locale"]
        .as_str()
        .is_some_and(|s| s == "en" || s.starts_with("en-"))
    {
        let first = initial.expect("ordinary English ICU locale");
        let expected = fixture["direct"].as_array().unwrap();
        assert_eq!(first["total"], 220);
        assert_eq!(first["rows"], json!(&expected[..25]));
        params["cursor"] = first["nextCursor"].clone();
        let mut wrong = params.clone();
        wrong["filter"] = json!({"query":"Café","accountId":"","currency":"BHD","flow":"expense","month":"2026-11"});
        assert!(direct.reader().activity(&wrong).is_err());
        let next = direct.reader().activity(&params).unwrap().unwrap();
        assert_eq!(next["rows"], json!(&expected[25..]));
        assert!(direct.reader().activity(&params).is_err());
        wrong.as_object_mut().unwrap().remove("cursor");
        assert_eq!(
            direct.reader().activity(&wrong).unwrap().unwrap()["total"],
            218
        );
    }
    for expected in fixture["monthly"].as_array().unwrap() {
        let params = json!({"operation":"transactions","revision":2,"filter":{"query":expected["query"],"accountId":expected["accountId"],"currency":"BHD","flow":"","month":"2026-11"}});
        let rows = expected["rows"].as_array().unwrap();
        for offset in (0..rows.len()).step_by(50) {
            let actual = direct
                .reader()
                .monthly_transactions(&params, offset)
                .unwrap()
                .unwrap();
            let end = (offset + 50).min(rows.len());
            assert_eq!(actual["total"], rows.len());
            assert_eq!(actual["rows"], json!(&rows[offset..end]));
            assert_eq!(
                actual["nextOffset"],
                if end < rows.len() {
                    json!(end)
                } else {
                    Value::Null
                }
            );
        }
        let mut wrong = params.clone();
        wrong["filter"]["accountId"] = json!("not-this-account");
        assert_eq!(
            direct
                .reader()
                .monthly_transactions(&wrong, 0)
                .unwrap()
                .unwrap()["total"],
            0
        );
        wrong["revision"] = json!(1);
        assert!(direct.reader().monthly_transactions(&wrong, 0).is_err());
    }
    let profile = Arc::new(f.create("native-finance-currencies").unwrap());
    let currency_roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let mut workspace = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile).unwrap();
    let cases = fixture["currencyCases"].as_array().unwrap();
    for (revision, case) in cases.iter().enumerate() {
        let request = json!({"operation":"preview","text":case["csv"],"accountName":"Currency comparison","positive":"expense","currency":case["code"]});
        let preview = workspace.csv_action(&request, None, at).unwrap().unwrap();
        assert_eq!(
            preview["preview"]["sample"][0]["formattedAmount"],
            case["formattedAmount"]
        );
        let save =
            json!({"operation":"commit","revision":revision,"previewId":preview["preview"]["id"]});
        assert_eq!(
            workspace.csv_action(&save, None, at).unwrap().unwrap()["added"],
            1
        );
    }
    let final_data: Value = serde_json::from_str(&finance_cold_read_text(&currency_roots)).unwrap();
    assert_eq!(final_data["revision"], 3);
    assert_eq!(
        final_data["transactions"],
        Value::Array(cases.iter().map(|v| v["row"].clone()).collect())
    );
    owner.remember_import(proof.clone()).unwrap();
    assert!(owner
        .commit_import(&p, Some(original_digest), &raw[..raw.len() - 1], at)
        .is_err());
    assert_eq!(before, fs::read(&slot).unwrap());
    owner.remember_import(proof.clone()).unwrap();
    let result = owner
        .commit_import(&p, Some(original_digest), &raw, at)
        .unwrap();
    assert_eq!(result["added"], 220);
    assert_eq!(result["duplicates"], 0);
    assert_eq!(result["revision"], 8);
    let after = fs::read(&slot).unwrap();
    assert_eq!(result["sha256"], format!("{:x}", Sha256::digest(&after)));
    assert!(owner
        .commit_import(&p, Some(original_digest), &raw, at)
        .is_err());
    let reopened = finance_cold_read_text(&roots);
    let members: std::collections::BTreeMap<&str, &RawValue> =
        serde_json::from_str(&reopened).unwrap();
    assert_eq!(members["opaque"].get(), "[1,2]");
    assert_eq!(members["clientUserId"].get(), r#""kept""#);
    assert_eq!(
        fixture["rowsSha256"],
        format!(
            "{:x}",
            Sha256::digest(members["transactions"].get().as_bytes())
        )
    );
    let digest: [u8; 32] = Sha256::digest(&after).into();
    for case in fixture["pages"].as_array().unwrap() {
        let mut request = json!({"operation":"transactions","revision":8,"filter":{"query":case["query"],"accountId":"","currency":"BHD","flow":"expense","month":"2026-11"}});
        let slots = case["slots"].as_array().unwrap();
        let first = owner
            .transaction_page(&request, Some(digest), None)
            .unwrap();
        assert_eq!(first["indices"], json!(&slots[..slots.len().min(25)]));
        assert_eq!(first["total"], slots.len());
        if slots.len() > 25 {
            request["cursor"] = first["nextCursor"].clone();
            let mut wrong = request.clone();
            wrong["filter"]["currency"] = json!("USD");
            assert!(matches!(
                owner.transaction_page(&wrong, Some(digest), None),
                Err(ordinary_finance_owner::FinancePublicationError::Stale)
            ));
            let next = owner
                .transaction_page(&request, Some(digest), None)
                .unwrap();
            assert_eq!(next["indices"], json!(&slots[25..slots.len().min(50)]));
            assert!(matches!(
                owner.transaction_page(&request, Some(digest), None),
                Err(ordinary_finance_owner::FinancePublicationError::Stale)
            ));
        } else {
            assert!(first["nextCursor"].is_null());
        }
    }
    let browse = json!({"operation":"transactions","revision":8});
    assert!(owner
        .transaction_page(&browse, Some([3; 32]), None)
        .is_err());
    let reverse: Vec<_> = (0u16..220).rev().flat_map(u16::to_le_bytes).collect();
    assert_eq!(
        owner
            .transaction_page(&browse, Some(digest), Some(&STANDARD.encode(reverse)))
            .unwrap()["indices"],
        json!((195..220).rev().collect::<Vec<_>>())
    );
    assert!(owner
        .transaction_page(&browse, Some(digest), Some(&STANDARD.encode([0; 440])))
        .is_err());
    proof["revision"] = json!(8);
    proof["duplicates"] = json!(220);
    proof["added"] = json!(0);
    p["revision"] = json!(8);
    owner.remember_import(proof).unwrap();
    let second = owner
        .commit_import(&p, Some(Sha256::digest(&after).into()), &raw, at)
        .unwrap();
    assert_eq!(second["added"], 0);
    assert_eq!(second["transactionCount"], 220);
    assert_eq!(second["revision"], 9);

    // Native preparation and the original producer must agree byte for byte,
    // including UTF-16 cuts, signed zero, non-ASCII and repeated occurrences.
    let fresh = OrdinarySourceRoots::prepare(Arc::new(f.create("native-finance-preview").unwrap()))
        .unwrap();
    let mut native = ordinary_finance_owner::OrdinaryFinanceOwner::open(fresh.clone()).unwrap();
    let input = fixture["csv"].as_str().unwrap();
    let opts = json!({"columns":fixture["proof"]["columns"],"accountName":"Local comparison","currency":"BHD","positive":"expense"});
    let first = native.preview_import(input, &opts, 0, None, 3).unwrap();
    let review = native.preview_import(input, &opts, 0, None, 3).unwrap();
    assert_ne!(first["proof"]["id"], review["proof"]["id"]);
    assert_eq!(review["proof"]["sha256"], fixture["proof"]["sha256"]);
    assert_eq!(
        review["confirmation"]["additionsSha256"],
        fixture["rowsSha256"]
    );
    assert_eq!(review["negativeZero"], json!([2]));
    assert!(review["sample"][0]["merchant"]
        .as_str()
        .unwrap()
        .ends_with('\u{fffd}'));
    let mut req = json!({"operation":"commit","revision":0,"columns":opts["columns"],"previewId":first["proof"]["id"]});
    assert!(native.commit_import(&req, None, &[], at).is_err());
    req["previewId"] = review["proof"]["id"].clone();
    native.remember_import(review["proof"].clone()).unwrap();
    let written = native.commit_import(&req, None, &[], at).unwrap();
    assert_eq!(written["added"], 220);
    let cold = finance_cold_read_text(&fresh);
    let members: std::collections::BTreeMap<&str, &RawValue> = serde_json::from_str(&cold).unwrap();
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(members["transactions"].get().as_bytes())
        ),
        fixture["rowsSha256"]
    );
    let cipher = fs::read(fresh.data_dir().join("finance/finance.bin")).unwrap();
    let digest = Some(Sha256::digest(&cipher).into());
    let repeated = native.preview_import(input, &opts, 1, digest, 3).unwrap();
    assert_eq!(repeated["proof"]["duplicates"], 220);
    assert_eq!(
        repeated["confirmation"]["additionsSha256"],
        format!("{:x}", Sha256::digest(b"[]"))
    );
    req["revision"] = json!(1);
    req["previewId"] = repeated["proof"]["id"].clone();
    assert_eq!(
        native.commit_import(&req, digest, &[], at).unwrap()["added"],
        0
    );
    assert!(native.commit_import(&req, digest, &[], at).is_err());
    let mut params = json!({"operation":"transactions","revision":2});
    assert!(native
        .cold_activity(&params, None, false)
        .unwrap()
        .is_null());
    let actual = native.cold_activity(&params, None, true).unwrap();
    assert_eq!(
        actual["rows"],
        json!(&fixture["activity"].as_array().unwrap()[..25])
    );
    assert_eq!(actual["total"], 220);
    params["cursor"] = actual["nextCursor"].clone();
    assert_eq!(
        native.cold_activity(&params, None, true).unwrap()["rows"],
        json!(&fixture["activity"].as_array().unwrap()[25..])
    );
    assert!(native.cold_activity(&params, None, true).is_err());
    let cut = json!({"operation":"transactions","revision":2,"filter":{"query":"xxxxxxxxxx","accountId":"","currency":"","flow":"","month":""}});
    assert_eq!(
        native.cold_activity(&cut, None, true).unwrap()["rows"],
        fixture["cut"]
    );
}

#[test]
fn ordinary_finance_removal_reopens_exact_survivors_and_reviewed_empty_source() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(f.create("finance-removal").unwrap())).unwrap();
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let slot = roots.data_dir().join("finance/finance.bin");
    let mut data = json!({"version":1,"revision":3,"clientUserId":"original-id","config":null,"link":null,"budgets":{"USD:Other":120},"items":[],"accounts":[],"transactions":[]});
    for id in ["drop", "keep"] {
        data["items"].as_array_mut().unwrap().push(json!({"id":id,"source":"csv","institution":"Ledger","status":"imported","lastSync":"2026-11-01T00:00:00.000Z","error":null}));
        data["accounts"].as_array_mut().unwrap().push(json!({"id":id,"itemId":id,"name":"Ledger","mask":"","type":"imported","currency":"USD","balanceMinor":null,"balanceAt":null}));
        data["transactions"].as_array_mut().unwrap().push(json!({"id":id,"itemId":id,"accountId":id,"date":"2026-11-01","merchant":"🚋","amountMinor":250,"currency":"USD","category":"Other","flow":"expense","pending":false}));
    }
    data["future"] = json!({"keep":true});
    data["transactions"][1]["extra"] = json!([1, 2, 3]);
    let before = original_envelope(&data, crate::protection::SecretPurpose::Finance);
    fs::write(&slot, &before).unwrap();
    let hash: [u8; 32] = Sha256::digest(&before).into();
    let mut remove = json!({"operation":"removeSource","itemId":"drop","revision":3,"accountCount":1,"transactionCount":2});
    assert!(owner.remove_local(&remove, Some(hash)).is_err());
    assert_eq!(fs::read(&slot).unwrap(), before);
    remove["transactionCount"] = json!(1);
    let outcome = owner.remove_local(&remove, Some(hash)).unwrap();
    assert_eq!(outcome["transactionCount"], 1);
    let mut expected = data;
    expected["revision"] = json!(4);
    for section in ["items", "accounts", "transactions"] {
        expected[section].as_array_mut().unwrap().remove(0);
    }
    assert_eq!(finance_cold_read(&roots), expected);
    let cleared = json!({"operation":"clearLocal","reviewId":"11111111-1111-4111-a111-111111111111","selection":"all-local-csv-finance","revision":4,"sourceCount":1,"accountCount":1,"transactionCount":1,"budgetCount":1});
    let after = fs::read(&slot).unwrap();
    assert!(owner
        .remove_local(&cleared, Some(Sha256::digest(&after).into()))
        .is_err());
    assert_eq!(fs::read(&slot).unwrap(), after);
    expected.as_object_mut().unwrap().remove("future");
    expected["transactions"][0]
        .as_object_mut()
        .unwrap()
        .remove("extra");
    let known = original_envelope(&expected, crate::protection::SecretPurpose::Finance);
    fs::write(&slot, &known).unwrap();
    let outcome = owner
        .remove_local(&cleared, Some(Sha256::digest(&known).into()))
        .unwrap();
    assert_eq!(outcome["transactionCount"], 0);
    assert_eq!(outcome["revision"], 5);
    let reopened = finance_cold_read(&roots);
    assert_ne!(reopened["clientUserId"], "original-id");
    assert_eq!(
        reopened,
        json!({"version":1,"revision":5,"clientUserId":reopened["clientUserId"],"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}})
    );
    assert!(owner
        .remove_local(&cleared, Some(Sha256::digest(&known).into()))
        .is_err());
}

#[test]
fn ordinary_finance_empty_configure_update_and_reviewed_clear_reopen_original_service() {
    use serde_json::{json, Value};
    use std::io::Write;
    use std::process::{Command, Stdio};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("finance-configure-empty-clear").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let mut workspace = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile).unwrap();
    assert!(!roots.data_dir().join("finance/finance.bin").exists());
    let receipt = workspace.configure_local(0, " synthetic-id ", " synthetic-secret ", "sandbox").unwrap();
    assert_eq!(receipt, json!({"revision":1,"configured":true,"environment":"sandbox"}));
    assert!(!receipt.to_string().contains("synthetic"));
    let old: Value = serde_json::from_str(&finance_cold_read_text(&roots)).unwrap();
    let original_client = old["clientUserId"].as_str().unwrap().to_owned();
    let receipt = workspace.configure_local(1, "new-synthetic-id", "new-synthetic-secret", "production").unwrap();
    assert_eq!(receipt, json!({"revision":2,"configured":true,"environment":"production"}));
    assert!(!receipt.to_string().contains("synthetic"));
    let reopened = workspace.reader().dashboard("2026-11", "USD", "2026-11-30").unwrap().unwrap();
    assert_eq!(reopened["state"]["revision"], 2);
    assert_eq!(reopened["state"]["clearEligible"], true);
    assert!(!reopened.to_string().contains("synthetic"));
    let review = workspace.source_action(&json!({"operation":"clearReview","revision":2})).unwrap().unwrap();
    let clear = json!({"operation":"clearLocal","revision":2,"reviewId":review["reviewId"],"selection":review["selection"],"sourceCount":review["sourceCount"],"accountCount":review["accountCount"],"transactionCount":review["transactionCount"],"budgetCount":review["budgetCount"]});
    let cleared = workspace.source_action(&clear).unwrap().unwrap();
    assert_eq!(cleared["revision"], 3);
    assert!(!cleared.to_string().contains("synthetic"));
    assert!(workspace.source_action(&clear).is_err());
    let raw = finance_cold_read_text(&roots);
    let saved: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(saved["revision"], 3);
    assert!(saved["config"].is_null());
    assert_ne!(saved["clientUserId"].as_str().unwrap(), original_client);
    assert!(saved["items"].as_array().unwrap().is_empty());
    let script = r#"
      import {readFileSync} from 'node:fs';
      import {createFinanceService} from './src/finance/service.mjs';
      const data=JSON.parse(readFileSync(0,'utf8'));
      const denied=()=>{throw Error('unexpected write or network');};
      const service=createFinanceService({store:{available:true,read:()=>data,write:denied},clientFactory:denied,openExternal:denied});
      const state=service.snapshot();await service.close();
      if(state.revision!==3||state.configured||state.link||state.items.length||state.accounts.length||state.transactions.length||Object.keys(state.budgets).length)process.exit(1);
    "#;
    let mut child = Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(raw.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn native_csv_blank_category_keeps_legacy_id_and_replays_without_duplicates() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let roots = OrdinarySourceRoots::prepare(Arc::new(f.create("finance-category-normalization").unwrap())).unwrap();
    let mut owner = ordinary_finance_owner::OrdinaryFinanceOwner::open(roots.clone()).unwrap();
    let csv = "Date,Description,Amount,Category\n2026-01-02,Sample,1.00,   ";
    let opts = json!({"accountName":"Synthetic","currency":"USD","positive":"expense",
        "columns":{"date":"Date","description":"Description","amount":"Amount","category":"Category","type":"Type"}});
    let review = owner.preview_import(csv, &opts, 0, None, 2).unwrap();
    assert_eq!(review["sample"][0]["category"], "Uncategorized");
    let account = review["sample"][0]["accountId"].as_str().unwrap();
    let old_key = r#"{"date":"2026-01-02","merchant":"Sample","amountMinor":100,"currency":"USD","category":"","flow":"expense","pending":false}"#;
    let mut hash = Sha256::new();
    hash.update(account.as_bytes()); hash.update([0]); hash.update(old_key.as_bytes()); hash.update([0]); hash.update(b"0");
    assert_eq!(review["sample"][0]["id"], format!("csv-{:x}", hash.finalize()));
    let req = json!({"operation":"commit","revision":0,"columns":opts["columns"],"previewId":review["proof"]["id"]});
    owner.remember_import(review["proof"].clone()).unwrap();
    assert_eq!(owner.commit_import(&req, None, &[], "2026-01-03T00:00:00.000Z").unwrap()["added"], 1);
    let mut cipher = zeroize::Zeroizing::new(fs::read(roots.data_dir().join("finance/finance.bin")).unwrap());
    let digest = Some(Sha256::digest(&*cipher).into());
    let plain = crate::protection::open_ordinary_record(&mut cipher, crate::protection::SecretPurpose::Finance).unwrap();
    let stored: serde_json::Value = serde_json::from_slice(plain).unwrap();
    assert_eq!(stored["transactions"][0]["category"], "Uncategorized");
    assert_eq!(stored["transactions"][0]["id"], review["sample"][0]["id"]);
    let again = owner.preview_import(csv, &opts, 1, digest, 2).unwrap();
    assert_eq!(again["proof"]["duplicates"], 1);
    assert_eq!(again["proof"]["added"], 0);
}

#[test]
fn native_finance_comma_decimal_binds_file_and_commit() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-comma-decimal").unwrap());
    let mut workspace = ordinary_finance_owner::OrdinaryFinanceWorkspace::open(profile).unwrap();
    let at = "2026-11-30T10:30:00.123Z";
    let csv = "Date;Description;Amount\n2026-11-30;Fresh vegetables;12,34";
    let file = json!({"operation":"filePreview", "revision":0, "name":"food.csv",
        "bytes":csv.len(), "sha256":format!("{:x}",Sha256::digest(csv.as_bytes())),
        "accountName":"Household", "currency":"USD", "positive":"expense", "format":"comma-decimal"});
    assert!(workspace.csv_action(&file, Some("wrong"), at).is_err());
    let review = workspace.csv_action(&file, Some(csv), at).unwrap().unwrap();
    assert_eq!(review["preview"]["sample"][0]["amountMinor"], 1234);
    let mut commit = json!({"operation":"commit","revision":0,"previewId":review["preview"]["id"],"format":"standard"});
    assert!(workspace.csv_action(&commit, None, at).is_err());
    commit["format"] = "comma-decimal".into();
    assert!(workspace.csv_action(&commit, None, at).is_err());
    let paste = json!({"operation":"preview","text":csv,"format":"comma-decimal",
        "accountName":"Household","currency":"USD","positive":"expense"});
    let review = workspace.csv_action(&paste, None, at).unwrap().unwrap();
    commit["previewId"] = review["preview"]["id"].clone();
    assert_eq!(workspace.csv_action(&commit, None, at).unwrap().unwrap()["added"], 1);
    assert!(workspace.csv_action(&commit, None, at).is_err());
}
