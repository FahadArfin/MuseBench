import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtemp,readFile,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,basename} from 'node:path';
import {createMobileHost} from '../../electron/mobile-host.mjs';

const [mode,dir]=process.argv.slice(2);
const hash=value=>createHash('sha256').update(value).digest('hex');
const original={
  version:1,port:2345,
  devices:['first','second'].map((id,i)=>({id,name:'Fixture tablet',createdAt:1700000000000+i,tokenHash:hash('inert-fixture-'+id),extra:{opaque:i}})),
  receipts:[{status:'pending',deviceId:'first',requestId:'old'},{status:'accepted',deviceId:'second',requestId:'other',extra:true}],
  unknownMetadata:{kept:true},cert:'inert test certificate placeholder',key:'inert test key placeholder'
};
const options={isEncryptionAvailable:()=>true,getSelectedStorageBackend:()=>'fixture'};
if(mode==='oracle') {
  const test=await mkdtemp(join(tmpdir(),'musebench-native-mobile-oracle-'));
  const file=join(test,'mobile-devices.bin');
  await writeFile(file,JSON.stringify(original),{flag:'wx'});
  const host=await createMobileHost({dataDir:test,service:{},protection:{...options,encryptString:s=>Buffer.from(s),decryptString:b=>b.toString()}});
  try {
    const before=await host.command({type:'status'});
    assert.equal(before.running,false);
    const after=await host.command({type:'revoke',id:'second'});
    assert.deepEqual(after.devices,[before.devices[0]]);
    process.stdout.write(JSON.stringify({before:original,after:JSON.parse(await readFile(file,'utf8')),rows:after.devices}));
  } finally {await host.close();}
} else if(mode==='original-read') {
  // The native test unwraps only its own known synthetic record under its held Windows profile.
  assert.equal(basename(dir),'native-mobile');
  const parts=[];for await(const chunk of process.stdin)parts.push(chunk);
  const {rawSha256,record}=JSON.parse(Buffer.concat(parts));
  assert.equal(record.unknownMetadata.kept,true);
  assert.equal(record.cert,original.cert);assert.equal(record.key,original.key);
  const host=await createMobileHost({dataDir:dir,service:{},protection:{...options,
    decryptString:b=>{assert.equal(hash(b),rawSha256);return JSON.stringify(record);},
    encryptString:()=>{throw Error('Original cold read unexpectedly wrote a file');}
  }});
  try {
    const value=await host.command({type:'status'});
    assert.equal(value.running,false);assert.equal(value.pairing,null);
    process.stdout.write(JSON.stringify(value.devices));
  } finally {await host.close();}
} else throw Error('Unknown mobile fixture action');
