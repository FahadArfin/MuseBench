use super::*;
use std::io::Write;

#[test]
fn terminal_output_is_deleted_unless_committed_and_never_overwrites() {
    let mut nonce=[0u8;16];
    getrandom::fill(&mut nonce).unwrap();
    let dir=std::env::temp_dir().join(format!("mb-terminal-output-{:032x}",u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let owner="terminal-output-fixture";
    let purpose=FilePurpose::CodeTerminalOutput;
    let files=RetainedFiles::new();
    let mut grants=files.grant_store(||1);
    let issue=|grants:&mut FileGrantStore,path:PathBuf| {
        let selected=files.retain(owner,purpose,path,true).unwrap();
        grants.issue(owner,purpose,selected,30_000).unwrap().id
    };

    let discarded=dir.join("discarded.txt");
    let grant=issue(&mut grants,discarded.clone());
    let mut pending=files.consume_file(&mut grants,owner,&grant,purpose).unwrap();
    pending.write_all(b"uncommitted").unwrap();
    drop(pending);
    assert!(!discarded.exists());
    assert!(files.consume_file(&mut grants,owner,&grant,purpose).is_err());

    let committed=dir.join("committed.txt");
    let grant=issue(&mut grants,committed.clone());
    let mut pending=files.consume_file(&mut grants,owner,&grant,purpose).unwrap();
    pending.write_all(b"confirmed output\n").unwrap();
    pending.sync_all().unwrap();
    commit_terminal_output(pending).unwrap();
    assert_eq!(std::fs::read(&committed).unwrap(),b"confirmed output\n");
    assert!(files.retain(owner,purpose,committed.clone(),true).is_err());

    let raced=dir.join("raced.txt");
    let grant=issue(&mut grants,raced.clone());
    std::fs::write(&raced,b"preserve existing").unwrap();
    assert!(files.consume_file(&mut grants,owner,&grant,purpose).is_err());
    assert_eq!(std::fs::read(&raced).unwrap(),b"preserve existing");
    let plain=std::fs::OpenOptions::new().read(true).write(true).open(&raced).unwrap();
    assert!(commit_terminal_output(plain).is_err());
    assert_eq!(std::fs::read(&raced).unwrap(),b"preserve existing");
    drop(grants);drop(files);
    std::fs::remove_file(committed).unwrap();
    std::fs::remove_file(raced).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
