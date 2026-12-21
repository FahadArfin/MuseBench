// A disposable record written by the original JS serializer, using a fresh
// per-record key protected by Windows through an anonymous pipe.
fn original_envelope(value: &serde_json::Value, purpose: crate::protection::SecretPurpose) -> Vec<u8> {
    original_envelope_text(&value.to_string(),purpose)
}
fn original_envelope_text(value:&str,purpose: crate::protection::SecretPurpose) -> Vec<u8> {
    use crate::protection::{SecretProtector, SecretPurpose};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let domain = match purpose {
        SecretPurpose::Finance => "finance",
        SecretPurpose::Spaces => "spaces",
        _ => panic!("unsupported fixture"),
    };
    let script = r#"
        import {createFinanceProtection} from './src/compat/finance-protection.mjs';
        import {createSpacesProtection} from './src/compat/spaces-protection.mjs';
        import {createInterface} from 'node:readline';
        const input=createInterface({input:process.stdin});
        const lines=input[Symbol.asyncIterator]();
        const ledger=(await lines.next()).value;
        const create=process.argv[1]==='spaces'?createSpacesProtection:createFinanceProtection;
        const protection=create({request:async(method,{key})=>{
            if(method!=='sealKey')throw Error('unexpected key request');
            process.stdout.write(key+'\n');
            return {sealed:(await lines.next()).value};
        }});
        const bytes=await protection.encrypt(ledger);
        process.stdout.write(bytes.toString('base64')+'\n');
        input.close();
    "#;
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut child = Command::new("node")
        .current_dir(checkout)
        .args(["--input-type=module", "-e", script, domain])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(input, "{value}").unwrap();
    let key = zeroize::Zeroizing::new(STANDARD.decode(output.next().unwrap().unwrap()).unwrap());
    let sealed = SecretProtector::windows()
        .protect(purpose, &key)
        .unwrap();
    writeln!(input, "{}", STANDARD.encode(sealed.envelope())).unwrap();
    drop(input);
    let ciphertext = STANDARD.decode(output.next().unwrap().unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    ciphertext
}
