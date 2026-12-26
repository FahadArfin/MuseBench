use super::*;
use std::path::PathBuf;

#[test]
fn saved_chat_cli_account_requires_the_pinned_credential_projection() {
    use musebench_core::msp_handshake::SAVED_CHAT_VERSION;
    for (state, expected) in [
        ("accountLogin", NativeAccountState::AccountLogin),
        ("apiKey", NativeAccountState::ApiKey),
        ("envKey", NativeAccountState::EnvironmentApiKey),
        ("loggedOut", NativeAccountState::NotLoggedIn),
        ("futureCredential", NativeAccountState::Unknown),
    ] {
        let account = json!({"credentialRequired":true, "state":state, "label":"private fixture"});
        assert_eq!(NativeAccountState::projected(SAVED_CHAT_VERSION, &account).unwrap(), expected);
    }
    for bad in [json!({}), json!({"state":"accountLogin"}),
        json!({"credentialRequired":"true","state":"accountLogin"})] {
        assert!(NativeAccountState::projected(SAVED_CHAT_VERSION, &bad).is_err());
    }
    assert_eq!(
        NativeAccountState::projected(SAVED_CHAT_VERSION, &json!({"state":"accountLogin","credentialRequired":false})).unwrap(),
        NativeAccountState::Unknown
    );
}

#[test]
fn allowance_matches_original_numeric_wrappers_and_iso_countdowns() {
    let value=json!({"subs_usage":{"tier":"Pro\n\u{0} tier","observedAtMs":0,"window":{"used_percent":12.5,"resets_at":"2026-12-09T18:20:30.125+02:30"},"weekly":{"usedPercent":125,"resetsAtMs":1_797_000_000_000.75}}});
    let usage=normalize_allowance(&value);
    assert_eq!(usage.tier.as_deref(),Some("Pro tier"));
    assert_eq!(usage.observed_at_ms,Some(0));
    assert_eq!(usage.windows[0].remaining_percent,87.5);
    assert_eq!(usage.windows[0].resets_at_ms,Some(1_796_831_430_125));
    assert_eq!(usage.windows[1].remaining_percent,0.);
    assert_eq!(usage.windows[1].resets_at_ms,Some(1_797_000_000_000));
    assert_eq!(normalize_allowance(&json!({"usage":{"window":{"usedPercent":"4","used_percent":4},"weekly":{"used_percent":-1}}})),NativeAllowance::default());
    assert_eq!(normalize_allowance(&json!({"window":{"usedPercent":0,"resets_at":1700000000}})).windows[0].resets_at_ms,Some(1700000000000));
    assert_eq!(normalize_allowance(&json!({"window":{"usedPercent":0,"resetsAtMs":"1700000000000","resets_at":1700000000}})).windows[0].resets_at_ms,None);
    assert!(normalize_allowance(&json!({"subs_usage":false,"usage":{"window":{"usedPercent":2}}})).windows.is_empty());
    assert_eq!(iso_millis("2024-02-29T24:00:00Z"),Some(1709251200000));
    assert_eq!(iso_millis("2024-02-29T24:00:01Z"),None);
    assert_eq!(iso_millis("2024-02-29T12:00:00"),None);
    assert_eq!(NativeAccountState::read(&json!("private-account-name")),NativeAccountState::Unknown);
}

#[test]
fn account_probe_is_sessionless_schema_pinned_and_waits_for_owned_cleanup() {
    let node=std::process::Command::new("node").args(["-p","process.execPath"]).output().unwrap();
    assert!(node.status.success());
    let app=PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
    let image=File::open(&app).unwrap();
    let base=std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let mut random=[0u8;8];getrandom::fill(&mut random).unwrap();
    let temp=base.join(format!("sessionless-account-{}-{}",std::process::id(),random.iter().map(|v|format!("{v:02x}")).collect::<String>()));
    std::fs::create_dir(&temp).unwrap();let env=CliEnvironment::for_fixture(&temp);let script=temp.join("serve");
    let fixture=r#"const assert=require('node:assert/strict'),readline=require('node:readline');
assert.deepEqual(process.argv.slice(2),['--provider','meta']);assert.equal(process.env.HOME,process.env.USERPROFILE);assert.equal(process.env.OPENAI_API_KEY,undefined);
const mode='MODE';let step=0;const frames=readline.createInterface({input:process.stdin});
const result=(id,result)=>console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
frames.on('line',s=>{const m=JSON.parse(s);step++;
if(step===1){assert.deepEqual(m,{jsonrpc:'2.0',id:1,method:'initialize',params:{clientInfo:{name:'musebench_billing',version:'0.1.0'},capabilities:{experimentalApi:true,userInputDialogs:false}}});
result(m.id,{serverInfo:{name:'inert fixture',version:'HOST_VERSION'},platformFamily:'windows',platformOs:'windows',museHome:'fixture',userAgent:'fixture',experimentalApi:true,schema:{version:1,fingerprint:mode==='schema'?'wrong':'HOST_FINGERPRINT',compatibilityEpoch:HOST_EPOCH},grantedCapabilities:[]});}
else if(step===2)assert.deepEqual(m,{jsonrpc:'2.0',method:'initialized'});
else if(step===3){assert.deepEqual(m,{jsonrpc:'2.0',id:2,method:'account/read',params:{}});if(mode==='silent')return;if(mode==='foreign'){result(888,{state:'accountLogin'});return;}result(m.id,{credentialRequired:true,state:mode==='api'?'apiKey':'accountLogin',label:'private label must not escape'});}
else if(step===4){assert.deepEqual(m,{jsonrpc:'2.0',id:3,method:'usage/refresh',params:{}});if(mode==='error'){console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,error:{code:-1,message:'private account diagnostic'}}));return;}result(m.id,mode==='direct'?{window:{usedPercent:20,resetsAtMs:1800000000000}}:{tierName:'Muse Plus',usage:{tier:'Pro'}});}
else {assert.equal(step,5);assert.deepEqual(m,{jsonrpc:'2.0',id:4,method:'usage/read',params:{}});result(m.id,{subs_usage:{tier:'Pro',window:{used_percent:10,resets_at:1800000000},weekly:{usedPercent:25}}});}});
frames.on('close',()=>{if(mode==='exit')process.exitCode=7;else if(mode==='hang')setInterval(()=>{},1000);});"#;
    let probe_version=|mode:&str,refresh:bool,bound:Duration,version:&'static str,host:&str,fingerprint:&str,epoch:u8|{
        let input=fixture.replace("MODE",mode).replace("HOST_VERSION",host)
            .replace("HOST_FINGERPRINT",fingerprint).replace("HOST_EPOCH",&epoch.to_string());
        std::fs::write(&script,input).unwrap();
        let ((mut peer,result),_)=run_probe(&image,&app,&env,&temp,Instant::now()+bound,||true,Probe::Account,|io|{io.cli_version=Some(version);exchange(io,refresh)})?;
        peer.eof().and_then(|()|peer.finish(true)).map_err(|_|ProcessError::Rejected)?;
        Ok::<_,ProcessError>(result)
    };
    let probe=|mode,refresh,bound| probe_version(mode,refresh,bound,
        musebench_core::msp_handshake::VERSION,musebench_core::msp_handshake::VERSION,FINGERPRINT,1);
    use musebench_core::msp_handshake::{CURRENT_VERSION, CURRENT_FINGERPRINT, VERSION};
    let pinned = musebench_core::msp_handshake::SAVED_CHAT_VERSION;
    let fingerprint = Handshake::for_sessionless(pinned).unwrap().schema_fingerprint();
    let status = probe_version("fallback",false,Duration::from_secs(4),pinned,pinned,fingerprint,2).unwrap();
    assert_eq!(status.state,NativeAccountState::AccountLogin);
    assert_eq!(status.host_version,pinned);
    assert!(!format!("{status:?}").contains("private label"));
    let allowance = probe_version("fallback",true,Duration::from_secs(4),pinned,pinned,fingerprint,2).unwrap();
    assert_eq!(allowance.usage.tier.as_deref(),Some("Muse Plus"));
    assert!(probe_version("fallback",false,Duration::from_secs(4),pinned,pinned,CURRENT_FINGERPRINT,2).is_err());
    let current=probe_version("fallback",true,Duration::from_secs(4),CURRENT_VERSION,CURRENT_VERSION,CURRENT_FINGERPRINT,2).unwrap();
    assert_eq!(current.host_version,CURRENT_VERSION);
    assert_eq!(current.schema_fingerprint,CURRENT_FINGERPRINT);
    assert_eq!(current.state,NativeAccountState::AccountLogin);
    assert_eq!(current.usage.windows.len(),2);
    for (host,fingerprint,epoch) in [(VERSION,CURRENT_FINGERPRINT,2),(CURRENT_VERSION,FINGERPRINT,2),(CURRENT_VERSION,CURRENT_FINGERPRINT,3)] {
        assert!(probe_version("fallback",true,Duration::from_secs(4),CURRENT_VERSION,host,fingerprint,epoch).is_err());
    }
    let good=probe("fallback",true,Duration::from_secs(4)).unwrap();
    assert_eq!(good.state,NativeAccountState::AccountLogin);assert!(!good.usage_unavailable);assert_eq!(good.usage.windows.len(),2);assert_eq!(good.usage.windows[0].remaining_percent,90.);assert_eq!(good.usage.windows[0].resets_at_ms,Some(1800000000000));
    assert_eq!(probe("direct",true,Duration::from_secs(4)).unwrap().usage.windows[0].remaining_percent,80.);
    let api=probe("api",true,Duration::from_secs(4)).unwrap();assert_eq!(api.state,NativeAccountState::ApiKey);assert!(api.usage.windows.is_empty());
    assert!(probe("fallback",false,Duration::from_secs(4)).unwrap().usage.windows.is_empty());
    assert!(probe("error",true,Duration::from_secs(4)).unwrap().usage_unavailable);
    for mode in ["schema","foreign","exit"]{assert!(probe(mode,true,Duration::from_secs(4)).is_err(),"{mode}");}
    assert!(probe("silent",true,Duration::from_millis(250)).is_err());
    assert!(probe("hang",true,Duration::from_secs(4)).is_err());
    drop(env);std::fs::remove_file(script).unwrap();
    // Only this newly allocated test subtree is removed after the real Job has exited.
    assert!(temp.is_absolute()&&temp.starts_with(base));std::fs::remove_dir_all(temp).unwrap();
}
