use musebench_core::chat_transcript;
use serde::Deserialize;
use std::{path::Path, process::Command};

#[derive(Deserialize)]
struct Fixture {
    source: Vec<u8>,
    expected: Vec<u8>,
}

#[test]
fn ordinary_transcript_matches_electron_bytes_from_the_real_source_reader() {
    let script = r#"
        import {createTranscriptReader} from './src/compat/ordinary-chat-transcript.mjs';
        import {exportTranscript} from './src/shared/chat-transcript.mjs';
        const target={projectId:'project',taskId:'task'}, selection='opened';
        const task={...target,id:'task',title:'🌙 Weekly',request:'draft\0',messages:[]};
        const source={getState:()=>({task}),readCodeSelection:()=>({target,selection})};
        const reader=createTranscriptReader({source,revision:()=>1,current:async()=>{}});
        const fixtures=[];
        for(const messages of [[],[
            {role:'system',text:'hidden'},
            {role:'assistant',text:'before the first user message'},
            {role:'user',text:task.request},
            {role:'user',text:task.request},
            {role:'assistant',text:'é𝌆'.repeat(4100)+'\r\nlast'}
        ],[{role:'user',text:'another question'},{role:'user',text:task.request}]]){
            task.messages=messages;
            const {id,bytes}=await reader.request({phase:'begin',...target,selection});
            let offset=0;const pages=[];
            while(offset<bytes){
                const result=await reader.request({phase:'read',id,offset});
                const page=Buffer.from(result.data,'base64');
                pages.push(page);offset+=page.length;
            }
            await reader.request({phase:'finish',id});
            fixtures.push({source:[...Buffer.concat(pages)],expected:[...Buffer.from(exportTranscript({task}))]});
        }
        console.log(JSON.stringify(fixtures));
    "#;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let bytes = std::fs::read(root.join("test/fixtures/transcript-de210cc7.json")).unwrap();
    if root.join("src/compat/ordinary-chat-transcript.mjs").exists() {
        let output = Command::new("node")
            .args(["--input-type=module", "-e", script])
            .current_dir(root)
            .output().unwrap();
        assert!(output.status.success(), "source fixture producer failed");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        );
    }
    let fixtures = serde_json::from_slice::<Vec<Fixture>>(&bytes).unwrap();
    assert_eq!(fixtures.len(), 3);
    for fixture in fixtures {
        let mut markdown = Vec::new();
        chat_transcript::render(&fixture.source, &mut markdown).unwrap();
        assert_eq!(markdown, fixture.expected);
    }
}
