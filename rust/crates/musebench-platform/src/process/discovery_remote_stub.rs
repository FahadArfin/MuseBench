//! A test-only peer on a reserved name. No DNS, sockets or profiles.
use super::*;
use std::cell::RefCell;

pub(super) const URL: &str = "https://offline-musebench.invalid/mcp";
const SESSION: &str = "test-only-session";
#[derive(Default)]
struct Peer {
    changed: bool,
    search: bool,
    approved: bool,
    requests: Vec<String>,
    listings: usize,
    calls: usize,
    deleted: bool,
}
thread_local! {
    static PEER:RefCell<Peer>=RefCell::new(Peer::default());
}
fn check_headers(headers: &Value) {
    assert_eq!(
        headers,
        &json!({"Accept-Language":"en-US","Cache-Control":"no-store","Pragma":"no-cache","MCP-Session-Id":SESSION,"MCP-Protocol-Version":"2025-06-18"})
    );
}
pub(super) fn delete(headers: &Value) -> Checked<()> {
    check_headers(headers);
    PEER.with(|p| {
        let mut p = p.borrow_mut();
        assert!(!p.deleted);
        p.deleted = true;
    });
    Ok(())
}

pub(super) fn post(headers: &Value, body: &[u8]) -> Checked<discovery_https::Response> {
    assert!(!body.contains(&b'\n'));
    let request: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(request["jsonrpc"], "2.0");
    let method = request["method"].as_str().unwrap();
    PEER.with(|p|{
        let mut p=p.borrow_mut();
        assert!(!p.deleted);
        p.requests.push(method.to_owned());
        if method!="initialize"{check_headers(headers);}
        let mut response=discovery_https::Response{
            status:200,content_type:"application/json".to_string(),session:None,body:vec![],
        };
        let result=match method{
            "initialize"=>{
                assert_eq!(p.approved,p.search);
                assert_eq!(headers,&preferences());
                assert_eq!(request["id"],1);
                assert_eq!(request["params"]["protocolVersion"],"2025-11-25");
                response.session=Some(SESSION.into());
                json!({"protocolVersion":"2025-06-18","serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}})
            }
            "notifications/initialized"=>{
                assert!(request.get("id").is_none());
                response.status=202;
                response.content_type.clear();
                return Ok(response);
            }
            "tools/list"=>{
                assert_eq!(p.approved,p.search);
                p.listings+=1;
                assert_eq!(request["id"],p.listings+1);
                let description=if p.changed && p.listings==2 {"changed"}else{"reviewed"};
                json!({"tools":[
                    {"name":"allowed","description":description,"inputSchema":{"type":"object","properties":{"n":{"type":"integer"}},"required":["n"]}},
                    {"name":"blocked","inputSchema":{"type":"object"}}
                ]})
            }
            "tools/call"=>{
                assert!(p.approved);
                assert_eq!(p.listings,2);
                assert_eq!(request["id"],4);
                assert_eq!(request["params"],json!({"name":"allowed","arguments":{"n":42}}));
                p.calls+=1;
                json!({"content":[{"type":"text","text":"received"}]})
            }
            _=>panic!("unexpected method"),
        };
        let reply=json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        if method=="tools/list"{
            response.content_type="text/event-stream".into();
            response.body=format!("data: {reply}\n\n").into_bytes();
        }else{
            response.body=serde_json::to_vec(&reply).unwrap();
        }
        Ok(response)
    })
}

fn preferences() -> Value {
    json!({"Accept-Language":"en-US","Cache-Control":"no-store","Pragma":"no-cache"})
}

#[test]
fn fresh_connection_rechecks_the_disclosed_catalog_before_one_approved_effect() {
    let definition = json!({"id":"global:demo","name":"demo","revision":"a".repeat(64),"disabledTools":["blocked"]});
    let search = json!({"query":""});
    let exercise = |job: Option<&Job>, changed: bool, signed:bool| {
        let mut definition=definition.clone();
        let bearer=signed.then_some("synthetic-review-only");
        if signed {definition["authBindingRevision"]=json!("b".repeat(64));}
        assert!(run(URL,&preferences(),Instant::now()+Duration::from_secs(1), &||true,&definition,&search,job,
            &||panic!("mismatched binding reached approval"),(!signed).then_some("synthetic-review-only")).is_err());
        let searching = job.is_none();
        PEER.with(|p| {
            *p.borrow_mut() = Peer {
                changed,
                search: searching,
                ..Default::default()
            }
        });
        let result = run(
            URL,
            &preferences(),
            Instant::now() + Duration::from_secs(5),
            &|| true,
            &definition,
            &search,
            job,
            &|| {
                PEER.with(|p| {
                    let mut p = p.borrow_mut();
                    assert!(!p.approved);
                    assert_eq!(p.listings, if searching { 0 } else { 2 });
                    p.approved = true;
                    true
                })
            },
            bearer,
        );
        PEER.with(|p| {
            let p = p.borrow();
            assert!(p.deleted);
            assert_eq!(p.listings, if searching { 1 } else { 2 });
            assert_eq!(p.approved, !changed);
            assert_eq!(p.calls, usize::from(!searching && !changed));
            assert_eq!(p.requests.len(), 2 + p.listings + p.calls);
        });
        result
    };
    let listing = exercise(None, false,false).unwrap();
    let row = &listing["sources"][0];
    assert_eq!(row["tools"].as_array().unwrap().len(), 1);
    assert_eq!(row["tools"][0]["name"], "allowed");
    let job = Job {
        token: 1,
        search: false,
        args: json!({"sourceId":"global:demo","catalogRevision":row["catalogRevision"],"tool":"allowed","arguments":{"n":42}}),
    };
    let receipt = exercise(Some(&job), false,false).unwrap();
    assert_eq!(receipt["outcome"], "completed");
    assert_eq!(receipt["result"]["content"][0]["text"], "received");
    assert!(exercise(Some(&job), true,false).is_err());
    assert_eq!(exercise(None,false,true).unwrap(),listing);
    assert_eq!(exercise(Some(&job),false,true).unwrap()["outcome"],"completed");
}
