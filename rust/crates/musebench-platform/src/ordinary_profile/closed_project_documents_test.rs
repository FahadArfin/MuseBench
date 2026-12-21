#[test]
fn project_document_browser_holds_selected_original_children_and_rejects_stale_rows() {
    use crate::ordinary_profile::OrdinaryProjectDocuments;
    use std::io::Read;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("project-documents").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-cold-navigation.mjs")
        .args(["seed", &data, &projects])
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let ids: serde_json::Value = serde_json::from_slice(&node.stdout).unwrap();
    let project = ids["projects"][1].as_str().unwrap();
    let task = ids["chats"][3].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(5);
    assert!(
        OrdinaryProjectDocuments::open(
            profile.clone(),
            project,
            ids["chats"][1].as_str().unwrap(),
            until()
        )
        .is_err()
    );
    let original = Path::new(&projects).join("deuxième");
    let reports = original.join("Reports");
    std::fs::create_dir(&reports).unwrap();
    let parent = original.join("ledger.pdf");
    std::fs::write(&parent, b"original selected project file").unwrap();
    std::fs::write(original.join(".hidden.pdf"), b"no").unwrap();
    std::fs::write(reports.join("different.docx"), b"child only").unwrap();
    let outside = Path::new(&projects).join("premier 月").join("other.pdf");
    std::fs::write(&outside, b"private to other project").unwrap();
    std::fs::hard_link(&outside, original.join("linked.pdf")).unwrap();
    let mut held = OrdinaryProjectDocuments::open(profile.clone(), project, task, until()).unwrap();
    let first = held.page();
    let names = first
        .rows
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["Reports", "ledger.pdf", "note.md", "package.json"]);
    held.enter(first.generation, 0, until()).unwrap();
    let nested = held.page();
    assert_eq!(nested.breadcrumb, "Reports");
    let mut child = held.open_document(nested.generation, 0, until()).unwrap();
    let mut content = String::new();
    child.read_to_string(&mut content).unwrap();
    assert_eq!(content, "child only");
    assert!(held.open_document(first.generation, 0, until()).is_err());
    drop(child);
    std::fs::write(reports.join("preview.html"),b"<link rel=stylesheet href=theme.css>").unwrap();
    std::fs::write(reports.join("theme.css"),b"body { color: navy }").unwrap();
    let page_file=std::fs::File::open(reports.join("preview.html")).unwrap();
    let scoped=OrdinaryProjectDocuments::for_chosen_html(profile.clone(),project,task,&page_file,until()).unwrap();
    assert_eq!(scoped.html_resource(&page_file,"preview.html","theme.css",until()).unwrap(),b"body { color: navy }");
    assert!(scoped.html_resource(&page_file,"preview.html","../ledger.pdf",until()).is_err());
    assert!(scoped.html_resource(&page_file,"preview.html","different.docx",until()).is_err());
    let other=Path::new(&projects).join("premier 月").join("preview.html");
    std::fs::write(&other,b"Separate selected HTML").unwrap();
    let outside_html=std::fs::File::open(other).unwrap();
    assert!(OrdinaryProjectDocuments::for_chosen_html(profile.clone(),project,task,&outside_html,until()).is_err());
    let note = std::fs::File::open(original.join("note.md")).unwrap();
    std::fs::write(reports.join("chart.png"), b"original local image bytes").unwrap();
    let markdown = OrdinaryProjectDocuments::for_chosen_markdown(profile.clone(), project, task, &note, until()).unwrap();
    assert_eq!(markdown.markdown_image(&note,"note.md","Reports/chart.png",until()).unwrap(), b"original local image bytes");
    for forbidden in ["Reports/theme.css","../ledger.pdf","Reports/different.docx"] {
        assert!(markdown.markdown_image(&note,"note.md",forbidden,until()).is_err());
    }
    assert!(markdown.markdown_image(&page_file,"note.md","Reports/chart.png",until()).is_err());
    assert!(OrdinaryProjectDocuments::for_chosen_markdown(profile.clone(),project,task,&outside_html,until()).is_err());
    held.parent(nested.generation, until()).unwrap();
    let listed = held.page();
    let initial = held.open_document(listed.generation, 1, until()).unwrap();
    let reviewed = crate::ordinary_profile::DocumentCommentSource::capture(&initial).unwrap();
    drop(initial);
    let namesake = Path::new(&projects).join("premier 月").join("ledger.pdf");
    std::fs::write(&namesake, b"another workspace").unwrap();
    let wrong = crate::ordinary_profile::DocumentCommentSource::capture(&std::fs::File::open(namesake).unwrap()).unwrap();
    assert!(held.reload_preview(&wrong, until()).is_err());
    std::fs::rename(&parent, original.join("former.pdf")).unwrap();
    std::fs::write(&parent, b"replacement").unwrap();
    assert!(held.open_document(listed.generation, 1, until()).is_err());
    let mut fresh = String::new();
    held.reload_preview(&reviewed, until()).unwrap().read_to_string(&mut fresh).unwrap();
    assert_eq!(fresh, "replacement");
    held.refresh(listed.generation, 0, until()).unwrap();
    let now = held.page();
    let index = now
        .rows
        .iter()
        .position(|r| r.name == "ledger.pdf")
        .unwrap();
    let mut selected = held.open_document(now.generation, index, until()).unwrap();
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&parent)
            .is_err()
    );
    let mut contents = String::new();
    selected.read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "replacement");
    drop(selected);
    let original_comments=|action:&str,before:&str|{
        let out=std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg("test/fixtures/native-cold-file-comments.mjs").args([action,&data,&projects,project,task,before]).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let baseline:serde_json::Value=serde_json::from_slice(&original_comments("seed","")).unwrap();
    let mut composer=crate::ordinary_profile::OrdinarySavedComposer::open(profile.clone(),project,task,until()).unwrap();
    let identity=crate::ordinary_profile::DocumentCommentSource::capture(&page_file).unwrap();
    let comments=[musebench_core::document_comments::FileComment{
        page:1,x:0.5,y:0.00001,quote:Some("project CSS".into()),note:" \tA local note \u{1f319}\nsecond line  ".into()
    }];
    let sha=baseline["revision"].as_str().unwrap();
    assert!(scoped.attach_file_comments(&mut composer,&identity,sha,&comments,&"a".repeat(16000),"plan",&[],until()).is_err());
    scoped.attach_file_comments(&mut composer,&identity,sha,&comments,"Retain unsent text","plan",&[],until()).unwrap();
    drop(composer);
    original_comments("verify",baseline["protectedHash"].as_str().unwrap());
    std::fs::write(reports.join("preview.html"),b"Changed after review").unwrap();
    let mut current=crate::ordinary_profile::OrdinarySavedComposer::open(profile.clone(),project,task,until()).unwrap();
    assert!(scoped.attach_file_comments(&mut current,&identity,sha,&comments,"Retain unsent text","plan",&[],until()).is_err());
    drop(current);
    let switch = r#"import {createController} from './src/controller/index.mjs';const [dataDir,projectsDir,id]=process.argv.slice(1);const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});const s=await c.dispatch({type:'selectTask',id});if(s.task.id!==id)throw Error('selected chat did not change');await c.close();"#;
    let run = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "--input-type=module",
            "-e",
            switch,
            &data,
            &projects,
            ids["chats"][2].as_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(markdown.markdown_image(&note,"note.md","Reports/chart.png",until()).is_err());
    assert!(scoped.html_resource(&page_file,"preview.html","theme.css",until()).is_err());
    assert!(held.open_document(now.generation, index, until()).is_err());
    assert!(held.reload_preview(&reviewed, until()).is_err());
}

#[test]
fn workspace_mcp_queries_share_one_selected_project_snapshot() {
    use musebench_core::workspace_mcp::{Event,Job,Session,Toolset};
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration,Instant};
    use serde_json::json;
    let fixture = Fixture::new();
    let profile=Arc::new(fixture.create("workspace-analysis").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let seed=std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-cold-navigation.mjs").args(["seed",&data,&projects])
        .output().unwrap();
    assert!(seed.status.success(),"{}",String::from_utf8_lossy(&seed.stderr));
    let ids:serde_json::Value=serde_json::from_slice(&seed.stdout).unwrap();
    let project=ids["projects"][1].as_str().unwrap();
    let task=ids["chats"][3].as_str().unwrap();
    let root=Path::new(&projects).join("deuxième");
    let path=root.to_str().unwrap();
    std::fs::write(root.join("types.ts"),"export interface HistoryTools { open(): void }\n").unwrap();
    std::fs::write(root.join("view.ts"),"import { HistoryTools } from './types';\nclass Panel implements HistoryTools { open() {} }").unwrap();
    std::fs::write(root.join("broken.ts"),"function incomplete() {").unwrap();
    std::fs::write(root.join("credentials.ts"),"const Withheld = true").unwrap();
    let mut calls=vec![];
    for op in ["definition","references","implementation","hover"] {
        calls.push(json!({"id":op,"operation":op,"path":"types.ts","line":1,"column":18}));
    }
    calls.extend([
        json!({"id":"s","operation":"workspace_symbols","query":"HT"}),
        json!({"id":"d","operation":"document_symbols","path":"view.ts"}),
        json!({"id":"e","operation":"syntax_diagnostics","path":"broken.ts"}),
        json!({"id":"denied","operation":"document_symbols","path":"credentials.ts"}),
    ]);
    let mut session=Session::new(Toolset::Analysis);
    session.receive(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#);
    let rpc=json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace_tool_batch","arguments":{"calls":calls}}});
    let Event::Run(request)=session.receive(&serde_json::to_vec(&rpc).unwrap()) else {panic!("valid batch rejected")};
    let job=Job::from_request(&request.to_request(),Toolset::Analysis).unwrap();
    let cancel=AtomicBool::new(false);
    let run=|task:&str,path:&str|roots.workspace_analysis(project,task,path,&job,&cancel,Instant::now()+Duration::from_secs(10));
    assert!(run(task,"different").is_err());
    assert!(run(ids["chats"][1].as_str().unwrap(),path).is_err());
    let answer=run(task,path).unwrap();
    let rows=answer["calls"].as_array().unwrap();
    assert_eq!(rows.len(),8);
    for (i,row) in rows[..7].iter().enumerate(){
        assert_eq!(row["status"],"completed","{row}");
        let result=&row["result"];
        assert_eq!(result["snapshot"],answer["snapshot"]);
        if i==3 {assert!(result["hover"]["display"].is_string(),"{result}");}
        else {assert!(!result["items"].as_array().unwrap().is_empty(),"{result}");}
    }
    assert_eq!(rows[7]["error"],"SEMANTIC_PATH");
    assert!(!answer.to_string().contains("Withheld"));
    let Event::Reply(response)=session.complete(job.token,Ok(answer)) else {panic!("batch not delivered")};
    let rpc:serde_json::Value=serde_json::from_slice(&response).unwrap();
    assert_ne!(rpc["result"]["isError"],true);
    cancel.store(true,std::sync::atomic::Ordering::Release);
    assert!(run(task,path).is_err());
}

