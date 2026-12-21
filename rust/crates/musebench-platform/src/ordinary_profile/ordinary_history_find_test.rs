#[test]
fn ordinary_history_find_matches_original_open_wal_and_utf16_cursors() {
    use musebench_core::ordinary_code_protocol::OrdinaryCodeHistoryFindParams;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("history-reader").unwrap())).unwrap();
    let script = r#"
        import {openControllerStorage} from './src/controller/storage-service.mjs';
        import {createHistoryStore} from './src/controller/chat-history.mjs';
        import {createDraftStore} from './src/controller/code-drafts.mjs';
        import {createPromptShelf} from './src/controller/prompt-shelf.mjs';
        import {createConversationImports} from './src/controller/conversation-imports.mjs';
        import {utf8Prefix} from './src/shared/native-host-protocol.mjs';
        const storage=openControllerStorage({dataDir:process.argv[1]}), db=storage.connection;
        const history=createHistoryStore(db), owner={projectId:'p',taskId:'t'};
        db.prepare('INSERT INTO tasks VALUES(?,?)').run('t',JSON.stringify({id:'t',projectId:'p'}));
        for(const [id,role,text] of [['s','system','match'],['a','user','🌙 İ match MATCH İ'],
            ['b','assistant','Ο'+'Σ ς MATCH final'],['c','assistant','no hit']]){
            history.put('t',{id,role,text});
        }
        db.prepare('INSERT INTO projects VALUES(?,?)').run('p',JSON.stringify({id:'p'}));
        const store=createDraftStore(db),shelf=createPromptShelf(db),shelves=[];
        for(const taskId of ['t',null]){
            const key='p:'+(taskId??'new'),draft={text:'Δ draft '+key,mode:'chat',files:[],images:[]};
            if(taskId){draft.files.push({path:'report.txt',hash:'a'.repeat(64)});draft.legacy={z:'🌙',a:0.0000001};}
            store.write(key,draft);
            shelf.put(key,{text:'first',mode:'plan',future:{b:1,a:2}});
            shelf.put(key,{text:'last 🌙',mode:'chat'});
            shelves.push({input:{projectId:'p',taskId},draft:JSON.stringify(draft),entries:shelf.list(key).map(row=>[row.id,JSON.stringify(row.draft)])});
        }
        const cases=[];
        function run(query,direction,cursor){
            const input={...owner,query,direction,...(cursor?{cursor}:{})};
            const result=history.find(input); cases.push({input,result});
            return result.hit&&{messageId:result.hit.messageId,offset:result.hit.offset};
        }
        let cursor;
        for(let i=0;i<5;i++)cursor=run('match','next',cursor);
        for(let i=0;i<4;i++)cursor=run('match','previous',cursor);
        run('i\u0307','next');run('\u0307','previous');run('ος','next');run('ς','previous');run('absent','next');
        const id='import:fixture-copy', fingerprint='a'.repeat(64), imported=[];
        const service=createConversationImports(db,history,{reader:{async close(){}}});
        db.prepare('INSERT INTO imported_chats VALUES(?,?,?,?,?)').run(id,fingerprint,'Saved chat',JSON.stringify({format:'chatgpt',messageCount:13,sourceName:'history.json'}),'2026-01-01');
        for(let i=0;i<13;i++)history.put(id,{id:'m'+i,role:i===0?'system':i%2?'user':'assistant',at:'time'+i,text:'🌙'+('é'.repeat(i===12?1500:i))+(i===0?' private-system-term':'')});
        for(const input of [{},{before:'m3'},{messageId:'m12',offset:1025},{messageId:'m0',offset:2}]) {
            const page=history.page({taskId:id,limit:input.messageId?1:10,...input});
            page.coverage='imported';
            for(const row of page.messages)row.text=utf8Prefix(row.text,2048);
            imported.push({input:{fingerprint,before:null,messageId:null,offset:0,...input},page});
        }
        const catalog=[];
        for(const query of ['','match','ΟΣ','\uFEFFsaved chat\uFEFF','private-system-term','éé','missing']){
            const hit=history.search('t',query),imported=service.search(query,null);
            catalog.push({query,result:{hits:hit?[['t',hit]]:[],imported}});
        }
        await service.close();
        const {createRustHostAdapter}=await import('./src/compat/rust-host-adapter.mjs');
        const {default:assert}=await import('node:assert/strict');
        // Add a long message only after recording the search oracle. Its text has no query hits.
        history.put('t',{id:'body',role:'assistant',turnId:'run',at:'yesterday',text:'🧭\n'.repeat(29000)+'\u000b'});
        const adapter=createRustHostAdapter({generation:'test',controller:{readChatHistory:v=>history.page(v),subscribe:()=>()=>{},async close(){}}});
        const pageInput={taskId:'t',pageSize:2},first=adapter.historyRead(pageInput);
        const secondInput={...pageInput,cursor:first.nextCursor};
        const expected=[first,adapter.historyRead(secondInput),adapter.historyContext({taskId:'t',messageId:'a'})];
        const specs=[{before:null,anchor:null},{before:first.messages[0].id,anchor:null},{before:null,anchor:'a'}];
        const bodyRef=first.messages.at(-1).bodyRef, bodies=[];let textCursor=null,offset=0;
        do{
            const part=adapter.messageTextRead({bodyRef,cursor:textCursor});
            const next=part.nextCursor?JSON.parse(Buffer.from(part.nextCursor.split('.')[0],'base64url')).offset:null;
            const spec={messageId:'body',projectId:'p',recordRevision:part.recordRevision,offset};
            bodies.push({spec,textCursor});
            offset=next;textCursor=part.nextCursor;
        }while(textCursor);
        process.stdout.write(JSON.stringify({cases,imported,catalog,shelves,specs,bodies:bodies.map(v=>v.spec)})+'\n');
        let wire='';for await (const chunk of process.stdin)wire+=chunk;
        const actual=JSON.parse(wire);
        for(const [i,{input,draft}] of shelves.entries()){
            const key='p:'+(input.taskId??'new'),raw=store.capture(key,JSON.parse(draft));
            const expect=input.taskId?JSON.stringify({...JSON.parse(draft),text:'edited 🌙\n二',mode:'chat',updatedAt:'2026-12-01T01:02:03.456Z'}):null;
            assert.equal(actual.plans[i].json,expect);
            store.writePrepared(key,raw,actual.plans[i].json);
            assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key)?.json??null,expect);
            assert.throws(()=>store.writePrepared(key,raw,actual.plans[i].json),/changed/);
        }
        for(let i=0;i<3;i++){
            const page=await adapter.nativeHistoryPage(i===1?secondInput:pageInput,specs[i].anchor,async scope=>{
                assert.deepEqual(scope,specs[i]);return actual.pages[i];
            });
            assert.deepEqual(page,expected[i]);
            for(const message of page.messages)assert.equal(adapter.messageTextRead({bodyRef:message.bodyRef}).coverage,page.coverage);
        }
        for(const [i,{spec,textCursor}] of bodies.entries()){
            const input={bodyRef,cursor:textCursor};
            const part=await adapter.nativeMessageTextRead(input,'t',async req=>{
                assert.deepEqual({projectId:'p',...req},spec);return actual.bodies[i];
            });
            assert.deepEqual(part,adapter.messageTextRead(input));
        }
        await adapter.close();
        storage.close();
    "#;
    let (directory, _) = roots.work_rehome_paths().unwrap();
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script, &directory])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let report: serde_json::Value = serde_json::from_str(&line).unwrap();
    for case in report["cases"].as_array().unwrap() {
        let input: OrdinaryCodeHistoryFindParams =
            serde_json::from_value(case["input"].clone()).unwrap();
        let found = roots
            .find_history(&input, Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert_eq!(found.as_ref(), Some(&case["result"]), "{}", case["input"]);
    }
    for case in report["imported"].as_array().unwrap() {
        let source = serde_json::from_value(case["input"].clone()).unwrap();
        let page = roots
            .read_imported_page(
                "import:fixture-copy",
                &source,
                Instant::now() + Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(page.as_ref(), Some(&case["page"]));
    }
    let mut wrong = report["imported"][0]["input"].clone();
    wrong["fingerprint"] = serde_json::json!("b".repeat(64));
    assert!(roots
        .read_imported_page(
            "import:fixture-copy",
            &serde_json::from_value(wrong).unwrap(),
            Instant::now() + Duration::from_secs(2)
        )
        .is_err());
    let mut plans=Vec::new();
    for case in report["shelves"].as_array().unwrap() {
        use sha2::{Digest,Sha256};
        let raw=case["draft"].as_str().unwrap();
        let source=serde_json::json!({"previousHash":format!("{:x}",Sha256::digest(raw.as_bytes())),"updatedAt":"2026-12-01T01:02:03.456Z"});
        let params=serde_json::from_value(serde_json::json!({"owner":case["input"],"text":if case["input"]["taskId"].is_null(){""}else{"edited 🌙\n二"},"mode":"chat","expectedDraftRevision":"1","files":[],"images":[],"annotations":[],"textOnly":true,"selection":"selected"})).unwrap();
        let plan=roots.prepare_draft(&params,&source,Instant::now()+Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(plan["previousHash"],source["previousHash"]);
        let mut stale=source;stale["previousHash"]=serde_json::json!("0".repeat(64));
        assert!(roots.prepare_draft(&params,&stale,Instant::now()+Duration::from_secs(2)).is_err());
        plans.push(plan);
        let input = serde_json::from_value(case["input"].clone()).unwrap();
        let shelf = roots
            .read_prompt_shelf(&input, Instant::now() + Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(
            shelf,
            serde_json::json!({"draft":case["draft"],"entries":case["entries"]})
        );
    }
    for case in report["catalog"].as_array().unwrap() {
        let input = serde_json::from_value(
            serde_json::json!({"query":case["query"],"includeArchived":false}),
        )
        .unwrap();
        let scope = crate::ordinary_profile::ChatSearchSource {
            tasks: vec![("t".into(), "p".into())],
        };
        let found = roots
            .search_saved_chats(&input, &scope, Instant::now() + Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(found, case["result"], "saved chat search {}", case["query"]);
    }
    let mut pages = Vec::new();
    for (index, spec) in report["specs"].as_array().unwrap().iter().enumerate() {
        let input=serde_json::from_value(serde_json::json!({"taskId":"t","pageSize":2,"cursor":if index>0 {Some("issued")}else{None}})).unwrap();
        let source = serde_json::from_value(
            serde_json::json!({"projectId":"p","before":spec["before"],"anchor":spec["anchor"]}),
        )
        .unwrap();
        pages.push(
            roots
                .read_task_page(&input, &source, Instant::now() + Duration::from_secs(2))
                .unwrap()
                .unwrap(),
        );
    }
    let mut bodies = Vec::new();
    for spec in report["bodies"].as_array().unwrap() {
        let source = serde_json::from_value(spec.clone()).unwrap();
        bodies.push(
            roots
                .read_message_body("t", &source, Instant::now() + Duration::from_secs(2))
                .unwrap()
                .unwrap(),
        );
    }
    let mut stale = report["bodies"][0].clone();
    stale["recordRevision"] = serde_json::json!("a".repeat(64));
    assert!(roots
        .read_message_body(
            "t",
            &serde_json::from_value(stale).unwrap(),
            Instant::now() + Duration::from_secs(2)
        )
        .is_err());
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            &serde_json::to_vec(&serde_json::json!({"pages":pages,"bodies":bodies,"plans":plans})).unwrap(),
        )
        .unwrap();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}

#[test]
fn native_long_portable_import_cold_roundtrip() {
    use crate::ordinary_profile::{ConversationReview, SavedImports};
    use musebench_core::chat_transcript::archive::{Kind, Writer};
    use musebench_core::conversation_import::{MESSAGE_ATTACHMENT_BYTES, SELECTED_BYTES};
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("long-portable-import").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(30);

    // A native retained row can exceed 2 MiB while still fitting the source's
    // UTF-16 limit. An inline archive file plus multilingual comments also
    // exceeds the original 1 MiB stored metadata cap.
    let body = format!("{} 🧭 final marker", "界".repeat(800_000));
    assert!(body.len() > SELECTED_BYTES);
    let note = "界".repeat(1000);
    let comments = vec![serde_json::json!({"text":note,"x":0.25,"y":0.75});40];
    let contents = vec![b'x';MESSAGE_ATTACHMENT_BYTES];
    let mut bytes = Vec::new();
    let mut writer = Writer::new(&mut bytes, deadline()).unwrap();
    let member = writer.file(Kind::Text, &contents).unwrap();
    let manifest = serde_json::json!({
        "format":"musebench-conversations","version":1,"conversations":[{
            "title":"Portable multilingual copy","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":1,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":1,"annotationCount":40,
            "withheldForPrivacy":0,"unavailableReferences":1,"messages":[{
                "ordinal":1,"role":"user","text":body,"at":null,"attachments":[
                    {"name":"Document.txt","sha256":format!("{:x}",Sha256::digest(&contents)),
                     "size":contents.len(),"mime":"text/plain","archivePath":member},
                    {"name":"Sent image","sha256":"a".repeat(64),"mime":"image/png",
                     "available":false,"archivePath":"","annotation":{"comments":comments}}
                ]
            }]
        }]
    });
    writer.finish(&serde_json::to_vec(&manifest).unwrap()).unwrap();
    let path = fixture.root.join("portable-long.zip");
    fs::write(&path, bytes).unwrap();

    let source = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
    let review = ConversationReview::prepare(profile.clone(), source, deadline()).unwrap();
    assert_eq!(review.export().conversations.len(), 1);
    assert_eq!(review.confirm(&[0], deadline()).unwrap(), (1,0));
    drop(review);

    let catalog = SavedImports::search(profile, "final marker", deadline()).unwrap();
    assert_eq!(catalog.items().len(), 1);
    assert_eq!(catalog.items()[0].attachment_count, 1);
    assert_eq!(catalog.items()[0].attachment_bytes, contents.len());
    let stored = catalog.open(0, deadline()).unwrap();
    assert_eq!(stored.messages.len(), 1);
    let row = &stored.messages[0];
    assert_eq!(row.text, body);
    assert_eq!(row.attachments[0].bytes(), contents.as_slice());
    let details = row.details.as_ref().unwrap();
    assert_eq!(details.references[1].comments.len(), 40);
    assert_eq!(details.references[1].comments[0].text, note);
    assert_eq!(details.source.as_ref().unwrap().parts, 1);
    let hit = row.hit.clone().unwrap();
    assert_eq!(&row.text[hit], "final marker");
}
