#[test]
fn ordinary_finance_plaid_loopback_matches_original_service_and_unknown_exchange_fences_retry() {
    use super::super::ordinary_finance_owner::{FinanceBankAction, OrdinaryFinanceWorkspace};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::{
        io::{Read, Write},
        net::{Ipv4Addr, TcpListener},
        process::{Command, Stdio},
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        },
        thread,
        time::Duration,
    };

    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<_> = map.keys().collect();
                keys.sort();
                let mut result = serde_json::Map::new();
                for key in keys {
                    result.insert(key.clone(), canonical(&map[key]));
                }
                Value::Object(result)
            }
            Value::Array(rows) => Value::Array(rows.iter().map(canonical).collect()),
            _ => value.clone(),
        }
    }
    fn fingerprint(value: &Value) -> String {
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&canonical(value)).unwrap())
        )
    }
    struct Server {
        port: u16,
        stop: Arc<AtomicBool>,
        calls: Arc<Mutex<Vec<(String, String)>>>,
        worker: Option<thread::JoinHandle<()>>,
    }
    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                // Preserve the original assertion instead of aborting during unwinding.
                if let Err(payload) = worker.join() {
                    if !thread::panicking() {
                        std::panic::resume_unwind(payload);
                    }
                }
            }
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let done = stop.clone();
    let captured = calls.clone();
    let worker = thread::spawn(move || {
        let (mut sync_count, mut remove_count, mut exchanges, mut link_checks) = (0usize, 0usize, 0usize, 0usize);
        while !done.load(Ordering::Acquire) {
            let (mut socket, _) = match listener.accept() {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut part = [0u8; 4096];
            let end = loop {
                let n = socket.read(&mut part).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&part[..n]);
                if let Some(pos) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                    break pos + 4;
                }
                assert!(bytes.len() < 32768);
            };
            let headers = std::str::from_utf8(&bytes[..end]).unwrap();
            let path = headers
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap()
                .to_owned();
            let length: usize = headers
                .lines()
                .find_map(|l| {
                    l.split_once(':')
                        .filter(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                        .map(|(_, v)| v.trim().parse().unwrap())
                })
                .unwrap();
            while bytes.len() < end + length {
                let n = socket.read(&mut part).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&part[..n]);
            }
            let request: Value = serde_json::from_slice(&bytes[end..end + length]).unwrap();
            assert_eq!(request["client_id"], "synthetic-client");
            assert_eq!(request["secret"], "synthetic-secret");
            let cursor = request["cursor"].as_str().unwrap_or("").to_owned();
            captured
                .lock()
                .unwrap()
                .push((path.clone(), cursor.clone()));
            let mut status = 200;
            let body = match path.as_str() {
                "/link/token/create" => {
                    json!({"link_token":"synthetic-link","expiration":"2026-12-10T12:00:00.000Z","hosted_link_url":"https://secure.plaid.com/hl/fixture"})
                }
                "/link/token/get" => {
                    link_checks+=1;
                    let tokens=if link_checks==3 {vec!["synthetic-partial","synthetic-partial","synthetic-lost"]}else{vec!["synthetic-public"]};
                    let rows=tokens.into_iter().map(|token|json!({"public_token":token,"institution":{"name":"Fixture Bank","institution_id":"ins-fixture"}})).collect::<Vec<_>>();
                    json!({"link_sessions":[{"finished_at":"2026-11-30T12:00:00.000Z","results":{"item_add_results":rows}}]})
                }
                "/item/public_token/exchange" => {
                    exchanges += 1;
                    if exchanges == 3 {
                        assert_eq!(request["public_token"],"synthetic-lost");
                        drop(socket);
                        continue;
                    }
                    if exchanges==2 {assert_eq!(request["public_token"],"synthetic-partial");}
                    json!({"item_id":if exchanges==2 {"bank-partial"}else{"bank-1"},"access_token":"synthetic-access"})
                }
                "/accounts/get" if sync_count==5 => {
                    let accounts=(0..101).map(|i|json!({"account_id":format!("over-{i}"),"name":"Fixture checking","type":"depository","balances":{"iso_currency_code":"USD","current":1}})).collect::<Vec<_>>();
                    json!({"accounts":accounts})
                }
                "/accounts/get" => {
                    json!({"accounts":[{"account_id":"acct","name":"Fixture checking","mask":"0042","type":"depository","balances":{"iso_currency_code":"USD","current":12.34}}]})
                }
                "/transactions/sync" => {
                    sync_count += 1;
                    match sync_count {
                        1 => {
                            assert_eq!(cursor, "");
                            json!({"added":[{"transaction_id":"pending","account_id":"acct","date":"2026-11-01","name":"Coffee","amount":4.5,"iso_currency_code":"USD","pending":true}],"modified":[],"removed":[],"has_more":false,"next_cursor":"c1"})
                        }
                        2 => {
                            assert_eq!(cursor, "c1");
                            json!({"added":[],"modified":[],"removed":[],"has_more":true,"next_cursor":"partial"})
                        }
                        3 => {
                            assert_eq!(cursor, "partial");
                            status = 400;
                            json!({"error_code":"TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION"})
                        }
                        4 => {
                            assert_eq!(cursor, "c1");
                            json!({"added":[{"transaction_id":"posted","pending_transaction_id":"pending","account_id":"acct","date":"2026-11-02","merchant_name":"Coffee","amount":4.5,"iso_currency_code":"USD","pending":false}],"modified":[],"removed":[],"has_more":false,"next_cursor":"c2"})
                        }
                        5 => {
                            assert_eq!(cursor, "c2");
                            json!({"added":[],"modified":[],"removed":[],"has_more":false,"next_cursor":"c3"})
                        }
                        6 | 7 => {
                            assert_eq!(cursor, "");
                            json!({"added":[],"modified":[],"removed":[],"has_more":false,"next_cursor":format!("c{sync_count}")})
                        }
                        _ => panic!("unexpected synthetic sync"),
                    }
                }
                "/item/remove" => {
                    remove_count += 1;
                    status = 400;
                    if remove_count == 1 {
                        json!({"error_code":"INVALID_CREDENTIALS"})
                    } else {
                        json!({"error_code":"ITEM_NOT_FOUND"})
                    }
                }
                _ => panic!("unexpected synthetic endpoint"),
            };
            let body = serde_json::to_vec(&body).unwrap();
            let header = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(header.as_bytes()).unwrap();
            socket.write_all(&body).unwrap();
        }
    });
    let server = Server {
        port,
        stop,
        calls,
        worker: Some(worker),
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("finance-plaid-mock").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let mut workspace = OrdinaryFinanceWorkspace::open(profile.clone()).unwrap();
    workspace
        .configure_local(0, "synthetic-client", "synthetic-secret", "sandbox")
        .unwrap();
    let initial = finance_cold_read_text(&roots);
    let at = "2026-11-30T12:00:00.000Z";
    let revision = |roots: &OrdinarySourceRoots| -> i64 {
        serde_json::from_str::<Value>(&finance_cold_read_text(roots)).unwrap()["revision"]
            .as_i64()
            .unwrap()
    };
    let mut actual = Vec::new();
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Connect)
        .unwrap();
    let result = workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    assert!(result.hosted_url().is_some());
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Finish)
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::SyncAll)
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(
            revision(&roots),
            FinanceBankAction::Reconnect("bank-1".into()),
        )
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Finish)
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(
            revision(&roots),
            FinanceBankAction::Disconnect("bank-1".into()),
        )
        .unwrap();
    assert!(workspace
        .bank_run_loopback(&review, at, server.port)
        .is_err());
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(
            revision(&roots),
            FinanceBankAction::Disconnect("bank-1".into()),
        )
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Connect)
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Finish)
        .unwrap();
    assert!(workspace
        .bank_run_loopback(&review, at, server.port)
        .is_err());
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    let before = server.calls.lock().unwrap().len();
    drop(workspace);
    let mut workspace = OrdinaryFinanceWorkspace::open(profile).unwrap();
    let dashboard = workspace.reader().dashboard("2026-11", "USD", "2026-11-30").unwrap().unwrap();
    assert_eq!(dashboard["state"]["link"],json!({"expiresAt":"2026-12-10T12:00:00.000Z","reconnect":false,"uncertain":true,"completedExchanges":1}));
    assert_eq!(dashboard["state"]["banks"][0]["id"],"bank-partial");
    assert!(!dashboard.to_string().contains("synthetic-"));
    if let Ok(review) = workspace.bank_review(revision(&roots), FinanceBankAction::Finish) {
        assert!(workspace
            .bank_run_loopback(&review, at, server.port)
            .is_err());
    }
    assert_eq!(server.calls.lock().unwrap().len(), before);
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Dismiss)
        .unwrap();
    workspace
        .bank_run_loopback(&review, at, server.port)
        .unwrap();
    actual.push(fingerprint(
        &serde_json::from_str::<Value>(&finance_cold_read_text(&roots)).unwrap(),
    ));
    assert_eq!(server.calls.lock().unwrap().len(),before,"offline link dismissal cannot contact the provider");
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Connect)
        .unwrap();
    workspace.bank_run_loopback(&review, at, server.port).unwrap();
    let review = workspace
        .bank_review(revision(&roots), FinanceBankAction::Finish)
        .unwrap();
    let failure = workspace.bank_run_loopback(&review, at, server.port).err().unwrap();
    assert_eq!(failure.message(), "Finance storage limit reached (16 institutions, 100 accounts, or 25,000 transactions).");
    let recovered: Value = serde_json::from_str(&finance_cold_read_text(&roots)).unwrap();
    assert_eq!(recovered["items"][0]["status"], "error");
    assert_eq!(recovered["items"][0]["cursor"], "");
    assert_eq!(recovered["items"][1]["status"], "connected");
    assert_eq!(recovered["items"][1]["cursor"], "c7");
    actual.push(fingerprint(&recovered));
    let script = r#"
      import {readFileSync} from 'node:fs';import {createHash} from 'node:crypto';import {createFinanceService} from './src/finance/service.mjs';
      let saved=JSON.parse(readFileSync(0,'utf8'));let syncCount=0,removeCount=0,exchanges=0,linkChecks=0;
      const clean=v=>Array.isArray(v)?v.map(clean):v&&typeof v==='object'?Object.fromEntries(Object.keys(v).sort().map(k=>[k,clean(v[k])])):v;
      const hashes=[],capture=()=>hashes.push(createHash('sha256').update(JSON.stringify(clean(saved))).digest('hex'));
      const fail=(code,message)=>{throw Object.assign(Error(message),{code});};
      const client={async call(path,p){switch(path){
       case '/link/token/create':return {link_token:'synthetic-link',expiration:'2026-12-10T12:00:00.000Z',hosted_link_url:'https://secure.plaid.com/hl/fixture'};
       case '/link/token/get':{const tokens=++linkChecks===3?['synthetic-partial','synthetic-partial','synthetic-lost']:['synthetic-public'];return {link_sessions:[{finished_at:'2026-11-30T12:00:00.000Z',results:{item_add_results:tokens.map(public_token=>({public_token,institution:{name:'Fixture Bank',institution_id:'ins-fixture'}}))}}]};}
       case '/item/public_token/exchange':if(++exchanges===3)throw Error('Plaid request stopped or timed out.');return {item_id:exchanges===2?'bank-partial':'bank-1',access_token:'synthetic-access'};
       case '/accounts/get':if(syncCount===5)return {accounts:Array.from({length:101},(_,i)=>({account_id:'over-'+i,name:'Fixture checking',type:'depository',balances:{iso_currency_code:'USD',current:1}}))};return {accounts:[{account_id:'acct',name:'Fixture checking',mask:'0042',type:'depository',balances:{iso_currency_code:'USD',current:12.34}}]};
       case '/transactions/sync':switch(++syncCount){
        case 1:if(p.cursor)throw Error('bad cursor');return {added:[{transaction_id:'pending',account_id:'acct',date:'2026-11-01',name:'Coffee',amount:4.5,iso_currency_code:'USD',pending:true}],modified:[],removed:[],has_more:false,next_cursor:'c1'};
        case 2:if(p.cursor!=='c1')throw Error('bad cursor');return {added:[],modified:[],removed:[],has_more:true,next_cursor:'partial'};
        case 3:if(p.cursor!=='partial')throw Error('bad cursor');return fail('TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION','retry');
        case 4:if(p.cursor!=='c1')throw Error('bad cursor');return {added:[{transaction_id:'posted',pending_transaction_id:'pending',account_id:'acct',date:'2026-11-02',merchant_name:'Coffee',amount:4.5,iso_currency_code:'USD',pending:false}],modified:[],removed:[],has_more:false,next_cursor:'c2'};
        case 5:if(p.cursor!=='c2')throw Error('bad cursor');return {added:[],modified:[],removed:[],has_more:false,next_cursor:'c3'};
        case 6:case 7:return {added:[],modified:[],removed:[],has_more:false,next_cursor:'c'+syncCount};
        default:throw Error('unexpected sync');}
       case '/item/remove':return ++removeCount===1?fail('INVALID_CREDENTIALS','Plaid credentials were rejected. Check your local connection setup.'):fail('ITEM_NOT_FOUND','This bank connection is no longer available. Reconnect it.');
       default:throw Error('unexpected endpoint');}}};
      const service=createFinanceService({store:{available:true,read:()=>saved,write:async next=>{saved=structuredClone(next);}},clientFactory:()=>client,openExternal:async()=>{},now:()=>new Date('2026-11-30T12:00:00.000Z')});
      await service.command({type:'link'});capture();
      await service.command({type:'finishLink'});capture();
      await service.command({type:'sync'});capture();
      await service.command({type:'link',itemId:'bank-1'});capture();
      await service.command({type:'finishLink'});capture();
      try{await service.command({type:'unlink',itemId:'bank-1'});throw Error('unlink unexpectedly succeeded');}catch(e){if(e.code!=='INVALID_CREDENTIALS')throw e;}capture();
      await service.command({type:'unlink',itemId:'bank-1'});capture();
      await service.command({type:'link'});capture();
      try{await service.command({type:'finishLink'});throw Error('exchange unexpectedly succeeded');}catch(e){if(!e.message.includes('timed out'))throw e;}capture();
      const before=exchanges;try{await service.command({type:'finishLink'});throw Error('retry unexpectedly succeeded');}catch(e){if(!e.message.includes('unknown outcome'))throw e;}if(exchanges!==before)throw Error('retried unknown exchange');
      await service.command({type:'cancelLink',acknowledgeUnknown:true});capture();
      await service.command({type:'link'});
      try{await service.command({type:'finishLink'});throw Error('capacity check unexpectedly succeeded');}catch(e){if(!e.message.startsWith('Finance storage limit reached'))throw e;}capture();await service.close();
      process.stdout.write(JSON.stringify(hashes));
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
        .write_all(initial.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "original local oracle failed");
    let expected: Vec<String> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        actual, expected,
        "native and original saved ledger fingerprints differ"
    );
    let calls = server.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path == "/item/public_token/exchange")
            .count(),
        4
    );
    assert_eq!(
        calls
            .iter()
            .filter(|(path, _)| path == "/transactions/sync")
            .map(|(_, cursor)| cursor.as_str())
            .collect::<Vec<_>>(),
        vec!["", "c1", "partial", "c1", "c2", "", ""]
    );
}
