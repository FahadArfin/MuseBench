use std::io::{self, Write};
use std::time::Duration;

// The owning Rust test compiles only this fixed source plus its captured,
// scrubbed JSONL constants. This process never executes another program,
// accesses the project, calls a provider or opens a socket.
const GOAL_PROMPT:&str="Continue this objective within the current run budget: Review the local fixture and verify its saved check Ω.\nVerify the existing work. Avoid repeating completed external actions. The app will run the saved validation profile when you finish.";
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let a: Vec<_> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["login"] => {
            assert!(std::env::var_os("META_API_KEY").is_none());
            println!("https://auth.meta.com/device?entry=fixture\nUser code ABCD-1234");
        }
        ["serve","--provider","meta"] => {
            use std::io::BufRead;
            assert!(std::env::var_os("META_API_KEY").is_none());
            let home=std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
            let mut lines=io::stdin().lock().lines();
            let first=lines.next().unwrap().unwrap();
            let catalog=first.contains("musebench_catalog") && std::env::current_exe().unwrap()
                .parent().unwrap().join("chat-enter.paced").is_file();
            assert!(first.contains("\"method\":\"initialize\""));
            if !catalog {
                assert!(first.contains("musebench_billing"));
                assert_eq!(home,std::env::current_dir().unwrap());
            }
            println!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"experimentalApi\":true,\"grantedCapabilities\":[],\"museHome\":\"fixture\",\"platformFamily\":\"windows\",\"platformOs\":\"windows\",\"schema\":{{\"version\":1,\"fingerprint\":\"{ACCOUNT_FINGERPRINT}\"}},\"serverInfo\":{{\"name\":\"inert\",\"version\":\"1.4.14\"}},\"userAgent\":\"inert\"}}}}");io::stdout().flush().unwrap();
            assert!(lines.next().unwrap().unwrap().contains("\"method\":\"initialized\""));
            if catalog {
                assert!(lines.next().unwrap().unwrap().contains("\"method\":\"model/list\""));
                println!("{}",r#"{"jsonrpc":"2.0","id":2,"result":{"providerId":"meta","source":"bundledCatalog","profileId":null,"models":[{"modelId":"muse-spark-1.3","displayLabel":"Local fixture","profileId":null,"providerId":"meta","isDefault":true,"isActive":true,"contextLimit":null,"outputLimit":1234,"description":null,"releaseDate":null,"cost":null,"variants":["low","medium","high"],"reasoningEffortVariants":[{"tier":"high","description":"deep"}],"defaultReasoningEffort":"medium"}]}}"#);
                io::stdout().flush().unwrap();
                assert!(lines.next().is_none());
                return;
            }
            assert!(lines.next().unwrap().unwrap().contains("\"method\":\"account/read\""));
            let state=if home.join("native-login-proof-api").exists(){"apiKey"}else{"accountLogin"};
            println!("{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"state\":\"{state}\"}}}}");io::stdout().flush().unwrap();
            assert!(lines.next().is_none());
        }
        ["skills","list","--json"]=>println!("{}",r#"{"skills":[{"id":"profile-only","scope":"user","activation":"on"}]}"#),
        ["skills","list","--json","--workspace",project] if project.ends_with("\\Selected") =>
            println!("{}",r#"{"skills":[{"id":"native-notes","display_name":"Notes","scope":"bundled","activation":"user-invocable-only","context_cost":{"startup_estimated_tokens":2,"invoke_estimated_tokens":8}},{"id":"native-notes"},{"id":"../bad"}]}"#),
        ["--version"] => println!("Muse CLI 1.4.14"),
        ["sandbox", "windows", "check"] => println!("backend=windows_elevated\nstatus=ready\nrunner_trusted=true\nrunner_version_matches=true\nsandbox_users_ready=true\ncapabilities_ready=true\nrestricted_network_required=true\nwfp_ready=true"),
        ["config", "status"] => {
            for plane in ["defaults", "policy"] {
                for source in ["system_file", "windows_machine_policy"] {
                    println!("plane={plane} source_class={source} state=absent");
                }
            }
        }
        ["exec", "--provider", "echo", ..] if a.last()==Some(&"Reply with MUSEBENCH_FORMAT_PROBE_ONLY") => print!("{ECHO}"),
        ["exec","--provider","meta","--json","--workspace",cwd,"--max-tool-output-bytes","65536",
            "--reasoning-effort","minimal","--max-model-steps","1","--permission-profile",":read-only",
            "--contributor-mode","off","--disable-write","--disable-shell","--disable-web-tools",
            "--disable-reminders","--disable-request-user-input","--no-foreign-personal-context","--no-session-log",
            "-c","hooks={}","-c","managed_hooks_path=null","-c","run.toolset=[]","--",prompt]
            if (std::path::Path::new(cwd).file_name()==Some(std::ffi::OsStr::new("finance-questions"))
            && prompt.contains("QUESTION:\nWhat was my spending?\n\nCOMPUTED FINANCIAL DATA:\n")
            && !prompt.contains("accountId") && prompt.contains("\"currency\":\"USD\"")) || (std::path::Path::new(cwd).file_name()==Some(std::ffi::OsStr::new("atelier 月"))
            && prompt.starts_with("Predict a useful next USER message")
            && prompt.contains("Here is the proposed plan.") && prompt.contains("CONVERSATION DATA:")) => {
            // Only the two fixed test questions are admitted. Return the same
            // protocol field the real CLI emits for the accepted finance prompt.
            let escaped = prompt.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            print!("{}", ACCEPTED.replace("Offline tool catalog fixture.",&escaped));
            io::stdout().flush().unwrap();
            std::thread::sleep(Duration::from_millis(380));
            if prompt.starts_with("Predict a useful next USER message") {
                print!("{}",ANSWER.replace("Pinned inert answer Ω.",r#"{\"prediction\":\"Please implement the reviewed plan.\"}"#));
            } else {
                print!("{ANSWER}");
            }
        }
        ["exec", "--provider", "meta", ..] if a.windows(2).any(|p|p==["--permission-profile",":read-only"])
            && a.windows(2).any(|p|p==["--max-model-steps","8"])
            && a.windows(2).any(|p|p==["--contributor-mode","off"])
            && ["--disable-write","--disable-shell","--disable-web-tools","--no-session-log",r#"run.toolset=["read_file","search"]"#].iter().all(|flag|a.contains(flag))
            && a.last().is_some_and(|s|s.contains("Independent correctness review.") && s.contains("Return only JSON:")) => {
            print!("{ACCEPTED}");
            io::stdout().flush().unwrap();
            std::thread::sleep(Duration::from_millis(650));
            print!("{}",ANSWER.replace("Pinned inert answer Ω.",r#"{\"findings\":[],\"unresolved\":[\"Offline fixture only.\"]}"#));
        }
        ["exec", "--provider", "meta", ..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log")
             && a.last().is_some_and(|s|s.contains(GOAL_PROMPT)) => {
            print!("{}",ACCEPTED.replace("Review this local note Ω.",&GOAL_PROMPT.replace('\n',"\\n")));
            io::stdout().flush().unwrap();
            std::thread::sleep(Duration::from_millis(250));
            print!("{ANSWER}");
        }
        ["exec","--provider","meta",..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log")
            && (0..4).any(|n|a.last().is_some_and(|s|s.ends_with(&format!("Four-stream presentation fixture channel {n}.")))) => {
            let lane=(0..4).find(|n|a.last().unwrap().ends_with(&format!("Four-stream presentation fixture channel {n}."))).unwrap();
            four_stream(lane);
        }
        ["exec","--provider","meta",..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log") &&
            a.last().is_some_and(|s|s.contains("Private-window first chat Ω.") || s.contains("Private-window second chat Ω.")) => {
            let first=a.last().unwrap().contains("Private-window first chat Ω.");
            let dir=std::env::current_exe().unwrap().parent().unwrap().to_owned();
            let receipt=if first{"window-first.pid"}else{"window-second.pid"};
            let mut pid=std::fs::OpenOptions::new().create_new(true).write(true).open(dir.join(receipt)).unwrap();
            write!(pid,"{}",std::process::id()).unwrap();drop(pid);
            print!("{ACCEPTED}");io::stdout().flush().unwrap();
            let deadline=std::time::Instant::now()+Duration::from_secs(90);
            while !dir.join("window-allow-first-completion").is_file() || !first {
                if std::time::Instant::now()>=deadline{std::process::exit(21);}
                std::thread::sleep(Duration::from_millis(20));
            }
            print!("{}", ANSWER.replace("Pinned inert answer Ω.", "Pinned inert answer Ω. [Readme](README.md)"));
        }
        ["exec","--provider","meta",..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log") &&
            a.last().is_some_and(|s|s.contains("Read first simultaneous fixture Ω.")||s.contains("Read second simultaneous fixture Ω.")) => {
            // These two test-only processes rendezvous in their own freshly compiled
            // directory. Both distinct PIDs must coexist before either can complete.
            let first=a.last().unwrap().contains("Read first simultaneous fixture Ω.");
            let own=if first{"first.pid"}else{"second.pid"};
            let other=if first{"second.pid"}else{"first.pid"};
            let exe=std::env::current_exe().unwrap();
            let dir=exe.parent().unwrap();
            let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(own)).unwrap();
            writeln!(file,"{}",std::process::id()).unwrap();
            drop(file);
            let prompt=if first{"Read first simultaneous fixture Ω."}else{"Read second simultaneous fixture Ω."};
            print!("{}",ACCEPTED.replace("Review this local note Ω.",prompt));io::stdout().flush().unwrap();
            let end=std::time::Instant::now()+Duration::from_secs(30);
            loop{
                if std::fs::read_to_string(dir.join(other)).ok().and_then(|s|s.trim().parse::<u32>().ok()).is_some_and(|id|id!=std::process::id()){break;}
                if std::time::Instant::now()>=end{std::process::exit(3);}
                std::thread::sleep(Duration::from_millis(15));
            }
            print!("{ANSWER}");
        }
        ["exec","--provider","meta",..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log") && (a.last().is_some_and(|s|s.contains("Source manifest") && (s.contains("Update the private Work fixture Ω.") || s.contains("Stop this private Work fixture Ω."))) || a.contains(&"--prompt-file") && std::env::current_dir().ok().is_some_and(|p|p.ancestors().nth(3).is_some_and(|r|r.file_name()==Some(std::ffi::OsStr::new("cold-legacy"))))) => {
            let cwd=std::env::current_dir().unwrap();
            let profile=cwd.ancestors().nth(3).unwrap();
            assert_eq!(profile.file_name().unwrap(),"cold-legacy");
            assert_eq!(cwd.parent().unwrap().file_name().unwrap(),"musebench-native-workspaces");
            let selected=std::fs::read_to_string(profile.join("work-runtime-selected.txt")).unwrap();
            assert!(selected.starts_with("work-") && selected.len()==41);
            assert_eq!(cwd.file_name().unwrap().to_str(),Some(selected.as_str()));
            let from_file;
            let prompt = if let Some(pair) = a.windows(2).find(|p| p[0] == "--prompt-file") {
                let request = std::path::Path::new(pair[1]);
                let temp = std::path::PathBuf::from(std::env::var_os("TEMP").unwrap());
                let parent = request.parent().unwrap();
                assert_eq!(parent.parent(), Some(temp.as_path()));
                assert_eq!(request.file_name().unwrap(), "request.txt");
                let nonce = parent.file_name().unwrap().to_str().unwrap().strip_prefix("musebench-prompt-").unwrap();
                assert!(nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit()));
                let metadata = std::fs::symlink_metadata(request).unwrap();
                assert!(metadata.is_file() && metadata.len() <= 262144);
                from_file = std::fs::read_to_string(request).unwrap();
                from_file.as_str()
            } else {
                a.last().copied().unwrap()
            };
            let current = prompt.rsplit_once("User request:\n").unwrap().1.lines().next().unwrap();
            assert!(matches!(current, "Update the private Work fixture Ω." | "Stop this private Work fixture Ω."));
            assert!(prompt.contains("figures.csv") && prompt.contains("Requested output kind: dashboard"));
            print!("{ACCEPTED}");io::stdout().flush().unwrap();
            std::thread::sleep(Duration::from_millis(850));
            if current == "Update the private Work fixture Ω." {
                let filename=cwd.join("work-artifact.json");
                let metadata=std::fs::symlink_metadata(&filename).unwrap();
                assert!(metadata.is_file() && !metadata.is_symlink() && metadata.len()<1_000_000);
                let output=r#"{"version":1,"kind":"dashboard","title":"Fixture updated by restricted Work","summary":"Read original work fixture.","sources":[],"metrics":[{"label":"April total","value":"23"}],"charts":[],"sections":[]}"#;
                std::fs::write(filename,output).unwrap();
            }
            print!("{ANSWER}");
        }
        ["exec", "--provider", "meta", ..] if a.contains(&"--disable-shell") && a.contains(&"--no-session-log")
             && a.last().is_some_and(|s|s.contains("Review this local note")) => {
            let exe = std::env::current_exe().unwrap();
            let dir = exe.parent().unwrap();
            if dir.join("chat-enter.paced").is_file() {
                // Each host gets its own freshly compiled peer. Record every
                // dispatch, including any accidental retry after Enter.
                let mut marker = std::fs::OpenOptions::new().create(true).append(true)
                    .open(dir.join("chat-enter.dispatches")).unwrap();
                marker.write_all(b"1").unwrap();
                drop(marker);
                if dir.join("chat-enter.auth").is_file() {
                    eprintln!("401 not logged in");
                    std::process::exit(1);
                }
                let frame = |s:&str| if a.windows(2).any(|p|p==["--model","muse-spark-1.3"]) {
                    s.replace("\"model_id\":\"fixture\"","\"model_id\":\"muse-spark-1.3\"")
                } else { s.to_owned() };
                print!("{}",frame(ACCEPTED));
                for (i, frames) in CHAT_REPLY.iter().enumerate() {
                    print!("{}",frame(frames));
                    io::stdout().flush().unwrap();
                    if i == 2 { break; }
                    let ack = dir.join(format!("chat-enter.ack-{i}"));
                    let until = std::time::Instant::now() + Duration::from_secs(20);
                    while !ack.is_file() {
                        assert!(std::time::Instant::now() < until, "Missing visible reply");
                        std::thread::sleep(Duration::from_millis(30));
                    }
                }
                return;
            }
            print!("{ACCEPTED}");
            io::stdout().flush().unwrap();
            // Keep the owned process alive long enough for a stop on a verified
            // accepted input to exercise the real Job cancellation path.
            std::thread::sleep(Duration::from_millis(650));
            print!("{ANSWER}");
        }
        _ => std::process::exit(2),
    }
}

// The private test host copies only its pinned finite fixture records into
// this newly compiled inert peer's own directory. Nothing is interpreted.
fn four_stream(lane:usize){
    use std::time::{SystemTime,UNIX_EPOCH,Instant};
    let dir=std::env::current_exe().unwrap().parent().unwrap().to_owned();
    let read=|leaf:&str|{
        let file=dir.join(format!("four-{lane}-{leaf}"));
        assert!(std::fs::metadata(&file).unwrap().len()<=2*1024*1024);
        std::fs::read_to_string(file).unwrap()
    };
    let prefix=read("start");let updates=read("updates");let end=read("finish");
    assert_eq!(updates.lines().count(),1200);
    let mut pid=std::fs::File::create_new(dir.join(format!("four-{lane}.pid"))).unwrap();
    write!(pid,"{}",std::process::id()).unwrap();drop(pid);
    let mut sink=io::stdout().lock();sink.write_all(prefix.as_bytes()).unwrap();sink.flush().unwrap();
    let epoch=||SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let deadline=Instant::now()+Duration::from_secs(70);
    let go=loop{
        if let Ok(s)=std::fs::read_to_string(dir.join("four-start-at")){
            if let Ok(n)=s.parse::<u64>(){break n;}
        }
        if Instant::now()>=deadline{std::process::exit(22);}
        std::thread::sleep(Duration::from_millis(10));
    };
    let start=Instant::now()+Duration::from_millis(go.saturating_sub(epoch()));
    for (tick,frame) in updates.lines().enumerate(){
        let at=start+Duration::from_millis(tick as u64*100+lane as u64*17);
        std::thread::sleep(at.saturating_duration_since(Instant::now()));
        writeln!(sink,"{frame}").unwrap();sink.flush().unwrap();
    }
    sink.write_all(end.as_bytes()).unwrap();sink.flush().unwrap();
}
