struct OriginalClaimHub(std::process::Child);
impl Drop for OriginalClaimHub{
    fn drop(&mut self){drop(self.0.stdin.take());let _=self.0.kill();let _=self.0.wait();}
}
impl OriginalClaimHub{
    fn start(root:&std::path::Path)->(Self,serde_json::Value){
        use std::{io::{BufRead,BufReader},process::{Command,Stdio},sync::mpsc,time::Duration};
    let directory = root.join("original-owner-hub");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let src = r#"import{createSpacesHub}from'./src/spaces/hub.mjs';import{randomBytes}from'node:crypto';import{mkdir}from'node:fs/promises';
const dataDir=process.argv[1],adminToken=randomBytes(32).toString('base64url');await mkdir(dataDir);
const h=await createSpacesHub({dataDir,adminToken,host:'127.0.0.1',port:0});
try{const r=await fetch(h.url+'/v1',{method:'POST',headers:{'Content-Type':'application/json','Authorization':'Bearer '+adminToken},body:JSON.stringify({op:'createSpace',name:'Claimed room',displayName:'Initial owner',description:''})});
if(r.status!==200)throw Error('Fixture provisioning failed');const result=await r.json();
const link=new URL('musebench-space://owner');link.searchParams.set('server',h.url);link.searchParams.set('space',result.spaceId);link.hash=result.ownerSetupSecret;
process.stdout.write(JSON.stringify(link.href)+'\n');for await(const _ of process.stdin){} }finally{await h.close()}"#;
    let mut hub=Self(Command::new("node")
        .current_dir(&repo)
        .args(["--input-type=module", "-e", src])
        .arg(&directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    let stdout = hub.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut line = String::new();
        let n = BufReader::new(stdout).read_line(&mut line).unwrap();
        let _ = tx.send((n, line));
    });
    let (len, link) = rx
        .recv_timeout(Duration::from_secs(12))
        .expect("original fixture hub did not start");
    assert!((1..=2200).contains(&len));
    let setup:serde_json::Value = serde_json::from_str(&link).unwrap();

        (hub,setup)
    }
    fn close(mut self){ use std::time::{Duration,Instant};
    drop(self.0.stdin.take());
    let deadline=Instant::now()+Duration::from_secs(8);
    loop {
        if let Some(status)=self.0.try_wait().unwrap(){assert!(status.success());break;}
        assert!(Instant::now()<deadline,"original hub did not close");
        std::thread::sleep(Duration::from_millis(15));
    }

    }
}
