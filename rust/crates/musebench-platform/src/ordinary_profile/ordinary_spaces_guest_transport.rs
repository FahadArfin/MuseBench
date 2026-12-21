use serde_json::{json, Value};
use std::{io::{Read, Write}, net::{Ipv4Addr, SocketAddrV4, TcpStream}, time::{Duration, Instant}};
use zeroize::{Zeroize, Zeroizing};

// This validates the reviewed authority without resolving it. The HTTPS
// transport also verifies every address and the certificate before sending.
pub(super) fn canonical_origin(raw: &str) -> Option<String> {
    if raw.len() > 512 || !raw.is_ascii() || raw.bytes().any(|b| b <= 32 || b >= 127) {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '\\', '?', '#', '@', '%']) {return None;}
    let (host, port) = match authority.split_once(':') {
        Some((host, p)) => {
            let port = p.parse::<u16>().ok()?;
            if port == 0 || port.to_string() != p { return None; }
            (host, Some(port))
        }
        None => (authority, None),
    };
    if scheme == "http" {
        let port = port?;
        return (host == "127.0.0.1" && port != 80).then(|| format!("http://127.0.0.1:{port}"));
    }
    if scheme != "https" || host.len()>253 || !host.contains('.') { return None; }
    let url = url::Url::parse(raw).ok()?;
    let dns = url.domain()?;
    if !dns.eq_ignore_ascii_case(host) || dns.split('.').any(|label|
        label.is_empty() || label.len()>63 || label.starts_with('-') || label.ends_with('-')
        || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        || matches!(dns.rsplit('.').next()?, "local"|"localhost"|"internal"|"lan"|"home"|"onion") { return None; }
    Some(url.origin().ascii_serialization())
}

mod https { include!("ordinary_spaces_guest_https.rs"); }

const BODY: usize = 800 * 1024;
const HEADER: usize = 16 * 1024;
const RESPONSE: usize = 8 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum GuestError { Invalid, Unavailable, Connectivity(&'static str), Denied, Conflict, UnknownOutcome }
impl GuestError {
    pub(super) fn read_error(self) -> super::SpacesRequestError {
        match self {
            Self::Connectivity(message) => super::SpacesRequestError::GuestConnectivity(message),
            _ => super::SpacesRequestError::Stale,
        }
    }
}

// Never Debug or serialize either credential-bearing type.
pub(super) struct ReviewedInvitation {
    pub(super) origin: String,
    pub(super) space_id: String,
    pub(super) owner: bool,
    secret: Zeroizing<String>,
}
pub(super) struct GuestToken(Zeroizing<String>);
impl GuestToken {
    pub(super) fn from_saved(token: &str) -> Option<Self> {
        credential(token).then(|| Self(Zeroizing::new(token.to_owned())))
    }
    pub(super) fn expose_for_protected_publication(&self) -> &str { &self.0 }
}
fn credential(value: &str) -> bool {
    value.len()==43 && value.bytes().all(|c|c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'))
}
fn uuid(value: &str) -> bool { super::library::uuid(value) }
fn text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.encode_utf16().count()<=max && !value.chars().any(|c| matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'))
}
impl ReviewedInvitation {
    pub(super) fn recovery_grant(&self)->Result<(String,GuestToken),GuestError>{
        use base64::{Engine,engine::general_purpose::URL_SAFE_NO_PAD};
        let mut bytes=[0u8;32];getrandom::fill(&mut bytes).map_err(|_|GuestError::Unavailable)?;
        let nonce=URL_SAFE_NO_PAD.encode(bytes);
        let token=derive_join_token(&self.space_id,self.owner,&self.secret,&nonce);
        Ok((nonce,GuestToken(Zeroizing::new(token))))
    }
    pub(super) fn parse(input: &str) -> Result<Self,GuestError> {
        if input.encode_utf16().count()>2200 {return Err(GuestError::Invalid)}
        let u=url::Url::parse(input).map_err(|_|GuestError::Invalid)?;
        if u.scheme()!="musebench-space" || !matches!(u.host_str(),Some("join"|"owner"))
            || !u.username().is_empty() || u.password().is_some() || u.port().is_some() || u.path()!="" {return Err(GuestError::Invalid)}
        let mut server=None; let mut space=None;
        for (key,value) in u.query_pairs() {
            match key.as_ref() {
                "server" if server.is_none()=>server=Some(value.into_owned()),
                "space" if space.is_none()=>space=Some(value.into_owned()),
                _=>return Err(GuestError::Invalid),
            }
        }
        let space_id=space.filter(|v|uuid(v)).ok_or(GuestError::Invalid)?;
        let server=server.ok_or(GuestError::Invalid)?;
        let origin=canonical_origin(&server).ok_or(GuestError::Invalid)?;
        let secret=u.fragment().filter(|s|credential(s)).ok_or(GuestError::Invalid)?;
        Ok(Self {origin,space_id,owner:u.host_str()==Some("owner"),secret:Zeroizing::new(secret.to_owned())})
    }
    #[cfg(test)]
    pub(super) fn join(self, peer:&super::peer::Peer, display_name:&str, deadline:Instant) -> Result<GuestToken,GuestError> {
        self.join_with_nonce(peer,display_name,None,deadline)
    }
    pub(super) fn join_with_nonce(self,peer:&super::peer::Peer,display_name:&str,nonce:Option<&str>,deadline:Instant)->Result<GuestToken,GuestError>{
        if !text(display_name,100) {return Err(GuestError::Invalid)}
        let mut body=json!({"op":if self.owner {"claimOwner"} else {"join"},"spaceId":self.space_id,"secret":self.secret.as_str(),"displayName":display_name});
        if let Some(nonce)=nonce{if !credential(nonce){return Err(GuestError::Invalid);}body["clientRecoveryNonce"]=nonce.into();}
        let result=post(&self.origin,peer,None,&body,deadline,true);
        if let Value::String(s) = &mut body["secret"] { s.zeroize(); }
        body["secret"]=Value::Null;
        let mut result=result?;
        if result["spaceId"]!=self.space_id {return Err(GuestError::UnknownOutcome)}
        let token=result["token"].as_str().filter(|s|credential(s)).ok_or(GuestError::UnknownOutcome)?.to_owned();
        if let Value::String(s) = &mut result["token"] { s.zeroize(); }
        result["token"]=Value::Null;
        Ok(GuestToken(Zeroizing::new(token)))
    }
}
// The original server ignores the optional nonce and returns its own token.
// Native peers can independently reconstruct the grant issued by the *first*
// successful redemption. Invitation ownership is still checked in its transaction.
pub(super) fn derive_join_token(space:&str,owner:bool,secret:&str,nonce:&str)->String{
    use base64::{Engine,engine::general_purpose::URL_SAFE_NO_PAD};
    let key=ring::hmac::Key::new(ring::hmac::HMAC_SHA256,secret.as_bytes());
    let mut ctx=ring::hmac::Context::with_key(&key);
    ctx.update(b"MuseBench Spaces recovery v1\0");
    ctx.update(if owner{b"claimOwner\0"}else{b"join\0"});ctx.update(space.as_bytes());ctx.update(b"\0");ctx.update(nonce.as_bytes());
    URL_SAFE_NO_PAD.encode(ctx.sign().as_ref())
}
// Never forward arbitrary input fields or any local-owner bearer. The server
// independently enforces these roles; a cached role is only an extra fence.
pub(super) fn request(origin:&str, peer:&super::peer::Peer, token:&GuestToken, space:&str, role:&str, operation:&str, fields:&Value, deadline:Instant) -> Result<Value,GuestError> {
    if !uuid(space) || !matches!(role,"owner"|"editor"|"commenter"|"viewer") {return Err(GuestError::Invalid)}
    let obj=fields.as_object().ok_or(GuestError::Invalid)?;
    let editor=matches!(role,"owner"|"editor");
    let commenter=editor || role=="commenter";
    let names:&[&str]=match operation {
        "read"=>&[],
        "page"=>&["pageId"],
        "comment" if commenter=>&["pageId","text"],
        "resolveComment" if commenter=>&["pageId","commentId","resolved"],
        "savePage" if editor=>&["pageId","expectedRevision","title","body"],
        "restorePage" | "readRevision" if editor=>&["pageId","revision","expectedRevision"],
        _=>return Err(GuestError::Invalid),
    };
    if obj.len()!=names.len() || !names.iter().all(|key|obj.contains_key(*key)) {return Err(GuestError::Invalid)}
    for key in ["pageId","commentId"] {
        if let Some(value)=obj.get(key) { if !(operation=="savePage" && key=="pageId" && value.is_null()) && !value.as_str().is_some_and(uuid) {return Err(GuestError::Invalid)} }
    }
    for key in ["revision","expectedRevision"] {
        if let Some(value)=obj.get(key) {if !(operation=="savePage" && key=="expectedRevision" && value.is_null()) && !value.as_u64().is_some_and(|n|n>0 && n<=9_007_199_254_740_991) {return Err(GuestError::Invalid)}}
    }
    if obj.get("resolved").is_some_and(|v|!v.is_boolean()) {return Err(GuestError::Invalid)}
    if obj.get("text").is_some_and(|v|!v.as_str().is_some_and(|s|text(s,4000))) || obj.get("title").is_some_and(|v|!v.as_str().is_some_and(|s|text(s,160))) {return Err(GuestError::Invalid)}
    if obj.get("body").is_some_and(|v|super::notes::text(v,100000,true).is_err()) {return Err(GuestError::Invalid)}
    let mut body=obj.clone();
    body.insert("op".into(),json!(operation));body.insert("spaceId".into(),json!(space));
    if operation=="savePage" {
        if body["pageId"].is_null() != body["expectedRevision"].is_null() {return Err(GuestError::Invalid)}
        if body["pageId"].is_null() {body.remove("pageId");body.remove("expectedRevision");}
        body.insert("type".into(),json!("note"));
    }
    post(origin,peer,Some(token.0.as_str()),&Value::Object(body),deadline,!matches!(operation,"read"|"page"|"readRevision"))
}
pub(super) fn administer(origin:&str,peer:&super::peer::Peer,token:&GuestToken,space:&str,role:&str,op:&str,value:&str,deadline:Instant)->Result<Value,GuestError>{
    if role!="owner" || !uuid(space){return Err(GuestError::Denied);}
    let mut body=json!({"op":op,"spaceId":space});
    let key=match op{
        "invite" if matches!(value,"viewer"|"commenter"|"editor")=>"role",
        "revokeInvite" if uuid(value)=>"inviteId",
        "removeMember" if uuid(value)=>"memberId",
        _=>return Err(GuestError::Invalid),
    };
    body[key]=json!(value);
    post(origin,peer,Some(token.0.as_str()),&body,deadline,true)
}
pub(super) fn publish_artifact(origin:&str, peer:&super::peer::Peer, token:&GuestToken, space:&str, role:&str, page:Option<(&str,u64)>, artifact:&Value, deadline:Instant)->Result<Value,GuestError> {
    if !uuid(space) || !matches!(role,"owner"|"editor") {return Err(GuestError::Invalid)}
    let normalized=super::listener::validated_artifact(artifact).map_err(|_|GuestError::Invalid)?;
    let title=normalized["title"].as_str().filter(|v|text(v,160)).ok_or(GuestError::Invalid)?;
    let mut body=json!({"op":"savePage","spaceId":space,"title":title,"type":"artifact","artifact":normalized});
    if let Some((id,revision))=page {
        if !uuid(id) || revision==0 || revision>=9_007_199_254_740_991 {return Err(GuestError::Invalid)}
        body["pageId"]=json!(id);body["expectedRevision"]=json!(revision);
    }
    post(origin,peer,Some(token.0.as_str()),&body,deadline,true)
}
fn post(origin:&str, peer:&super::peer::Peer, token:Option<&str>, body:&Value, deadline:Instant, mutation:bool) -> Result<Value,GuestError> {
    if !peer.allows(origin) || Instant::now()>=deadline {return Err(GuestError::Invalid)}
    let payload=Zeroizing::new(serde_json::to_vec(body).map_err(|_|GuestError::Invalid)?);
    if payload.len()>BODY {return Err(GuestError::Invalid)}
    let deadline=deadline.min(Instant::now()+Duration::from_secs(12));
    if origin.starts_with("https://") {
        return https::post(origin, token, &payload, deadline, mutation);
    }
    let port = origin.strip_prefix("http://127.0.0.1:").and_then(|s|s.parse::<u16>().ok()).ok_or(GuestError::Invalid)?;
    let timeout=deadline.saturating_duration_since(Instant::now());
    let addr=SocketAddrV4::new(Ipv4Addr::LOCALHOST,port);
    let mut stream=TcpStream::connect_timeout(&addr.into(),timeout).map_err(|_|GuestError::Unavailable)?;
    peer.check(&stream)?;
    stream.set_read_timeout(Some(timeout)).map_err(|_|GuestError::Unavailable)?;
    stream.set_write_timeout(Some(timeout)).map_err(|_|GuestError::Unavailable)?;
    let auth=token.map(|s|format!("Authorization: Bearer {s}\r\n")).unwrap_or_default();
    let header=Zeroizing::new(format!("POST /v1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth}Connection: close\r\n\r\n",payload.len()));
    let mut auth=auth;auth.zeroize();
    for mut remaining in [header.as_bytes(),payload.as_slice()] {
        while !remaining.is_empty() {
            let left=deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {return Err(if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable})}
            stream.set_write_timeout(Some(left)).map_err(|_|if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable})?;
            match stream.write(remaining) {
                Ok(0)=>return Err(if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable}),
                Ok(n)=>remaining=&remaining[n..],
                Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,
                Err(_)=>return Err(if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable}),
            }
        }
    }
    let mut bytes=Zeroizing::new(Vec::new()); let mut chunk=[0u8;8192];
    loop {
        if Instant::now()>=deadline {return Err(if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable})}
        let remaining=deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(12));
        stream.set_read_timeout(Some(remaining)).map_err(|_|if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable})?;
        let count=stream.read(&mut chunk).map_err(|_|if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable})?;
        if count==0 {break} if bytes.len()+count>HEADER+RESPONSE {return Err(GuestError::UnknownOutcome)}
        bytes.extend_from_slice(&chunk[..count]);
    }
    chunk.zeroize();
    let split=bytes.windows(4).position(|w|w==b"\r\n\r\n").filter(|n|*n<=HEADER).ok_or(GuestError::UnknownOutcome)?;
    let headers=std::str::from_utf8(&bytes[..split]).map_err(|_|GuestError::UnknownOutcome)?;
    let mut lines=headers.split("\r\n"); let status=lines.next().ok_or(GuestError::UnknownOutcome)?;
    if !status.starts_with("HTTP/1.1 ") || status.as_bytes().get(12) != Some(&b' ') || !status.as_bytes()[9..12].iter().all(u8::is_ascii_digit) {return Err(GuestError::UnknownOutcome)}
    let mut length=None;
    for line in lines {
        let (key,value)=line.split_once(':').ok_or(GuestError::UnknownOutcome)?;
        if key.eq_ignore_ascii_case("transfer-encoding") {return Err(GuestError::UnknownOutcome)}
        if key.eq_ignore_ascii_case("content-length") {
            if length.is_some() {return Err(GuestError::UnknownOutcome)}
            length=Some(value.trim().parse::<usize>().map_err(|_|GuestError::UnknownOutcome)?);
        }
    }
    let body=&bytes[split+4..];
    if length!=Some(body.len()) || body.len()>RESPONSE {return Err(GuestError::UnknownOutcome)}
    let code = status.split_whitespace().nth(1).and_then(|n|n.parse::<u16>().ok()).ok_or(GuestError::UnknownOutcome)?;
    decode_response(code, body, mutation)
}

fn decode_response(code:u16, body:&[u8], mutation:bool)->Result<Value,GuestError> {
    if body.len()>RESPONSE {return Err(GuestError::UnknownOutcome)}
    let response:Value=serde_json::from_slice(body).map_err(|_|GuestError::UnknownOutcome)?;
    if code == 200 {return Ok(response)}
    // Only complete, bounded, original hub errors with matching status and
    // codes establish a definite rejection. Never surface remote error text.
    let kind=response["code"].as_str();
    let error=match (code,kind) {
        (409,Some("CONFLICT"))=>GuestError::Conflict,
        (401,Some("UNAUTHORIZED")) | (403,Some("FORBIDDEN"))=>GuestError::Denied,
        (400,Some("INVALID_INPUT")) | (404,Some("NOT_FOUND")) | (409,Some("LIMIT_REACHED")) | (413,Some("BODY_TOO_LARGE"))=>GuestError::Invalid,
        _=>if mutation {GuestError::UnknownOutcome} else {GuestError::Unavailable},
    };
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn invite(server:&str) -> String { format!("musebench-space://join?server={}&space=00000000-0000-4000-8000-000000000001#{}",url::form_urlencoded::byte_serialize(server.as_bytes()).collect::<String>(),"A".repeat(43)) }
    #[test]
    fn spaces_https_origin_binds_credentials_to_reviewed_peer() {
        let remote = "https://hub.example.org:8443";
        assert_eq!(canonical_origin("https://Hub.Example.org:443/").as_deref(), Some("https://hub.example.org"));
        let invitation=ReviewedInvitation::parse(&invite(remote)).ok().unwrap();
        let peer=super::super::peer::Peer::review_origin(&invitation.origin).unwrap();
        assert!(peer.allows(remote));
        for other in ["https://hub.example.org", "https://other.example.org:8443", "http://127.0.0.1:8443"] {
            assert!(!peer.allows(other));
            assert_eq!(post(other,&peer,None,&json!({}),Instant::now()+Duration::from_secs(1),true),Err(GuestError::Invalid));
        }
        for bad in ["https://127.0.0.1","http://hub.example.org","https://localhost","https://a.local",
            "https://example.org:0","https://u@example.org","https://example.org/..","https://example.org?x",
            "https://example.org#x","https://example.org%2f","https://example.org:0443"] {
            assert!(canonical_origin(bad).is_none(),"{bad}");
        }
    }
    #[test] fn invitation_http_is_strictly_loopback_and_exact() {
        let parsed=ReviewedInvitation::parse(&invite("http://127.0.0.1:1234")).ok().unwrap();
        assert_eq!(parsed.origin,"http://127.0.0.1:1234");
        assert!(ReviewedInvitation::parse(&invite("http://localhost:1234")).is_err());
        assert!(ReviewedInvitation::parse(&invite("http://127.0.0.2:1234")).is_err());
        assert!(ReviewedInvitation::parse(&invite("http://127.0.0.1:1234/path")).is_err());
        assert!(ReviewedInvitation::parse(&(invite("http://127.0.0.1:1234")+"x")).is_err());
    }
    #[test] fn joins_only_the_reviewed_loopback_server() {
        use std::net::TcpListener;
        let listener=TcpListener::bind((Ipv4Addr::LOCALHOST,0)).unwrap();
        let port=listener.local_addr().unwrap().port();
        let server=std::thread::spawn(move || {
            let (mut socket,_)=listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut buffer=Vec::new(); let mut chunk=[0;1024];
            loop {
                let n=socket.read(&mut chunk).unwrap(); assert_ne!(n,0); buffer.extend_from_slice(&chunk[..n]);
                if let Some(split)=buffer.windows(4).position(|w|w==b"\r\n\r\n") {
                    let headers=std::str::from_utf8(&buffer[..split]).unwrap();
                    let size:usize=headers.lines().find_map(|line|line.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                    if buffer.len()>=split+4+size {
                        let request:Value=serde_json::from_slice(&buffer[split+4..split+4+size]).unwrap();
                        assert_eq!(request["op"],"join"); assert_eq!(request["displayName"],"Test");
                        let body=json!({"spaceId":request["spaceId"],"token":"B".repeat(43)}).to_string();
                        write!(socket,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
                        break;
                    }
                }
            }
        });
        let review=ReviewedInvitation::parse(&invite(&format!("http://127.0.0.1:{port}"))).ok().unwrap();
        let peer=super::super::peer::Peer::review(port).ok().unwrap();
        let token=review.join(&peer,"Test",Instant::now()+Duration::from_secs(5)).ok().unwrap();
        assert_eq!(token.expose_for_protected_publication(),"B".repeat(43));
        server.join().unwrap();
    }

    #[test] fn complete_conflicts_are_distinct_from_truncated_responses() {
        fn run(truncated:bool)->GuestError {
            use std::net::TcpListener;
            let listener=TcpListener::bind((Ipv4Addr::LOCALHOST,0)).unwrap();
            let port=listener.local_addr().unwrap().port();
            let server=std::thread::spawn(move || {
                let (mut socket,_)=listener.accept().unwrap();
                let mut request=Vec::new();let mut bytes=[0u8;4096];
                loop {
                    let n=socket.read(&mut bytes).unwrap();assert_ne!(n,0);request.extend_from_slice(&bytes[..n]);
                    if let Some(split)=request.windows(4).position(|w|w==b"\r\n\r\n") {
                        let headers=std::str::from_utf8(&request[..split]).unwrap();
                        let length:usize=headers.lines().find_map(|s|s.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                        if request.len()>=split+4+length {break}
                    }
                }
                let body=r#"{"error":"changed","code":"CONFLICT"}"#;
                let declared=body.len()+usize::from(truncated);
                write!(socket,"HTTP/1.1 409 Error\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n{body}").unwrap();
            });
            let peer=super::super::peer::Peer::review(port).ok().unwrap();
            let token=GuestToken::from_saved(&"B".repeat(43)).unwrap();
            let body=json!({"op":"savePage","spaceId":"00000000-0000-4000-8000-000000000001"});
            let result=post(&format!("http://127.0.0.1:{port}"),&peer,Some(token.0.as_str()),&body,Instant::now()+Duration::from_secs(5),true).unwrap_err();
            server.join().unwrap();result
        }
        assert_eq!(run(false),GuestError::Conflict);
        assert_eq!(run(true),GuestError::UnknownOutcome);
    }

}
