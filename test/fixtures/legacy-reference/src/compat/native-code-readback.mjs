// One finite, inherited Rust-owner operation on a marked disposable profile.
// No provider, SQL, general dispatch, module/path selection or native window.
import {readFile,lstat,open} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {validateFixtureProfile,openFixtureController} from './rust-host.mjs';
import {createRustHostAdapter} from './rust-host-adapter.mjs';
import {identifier} from '../shared/native-host-protocol.mjs';
import {CONTINUATION_LIFECYCLE_DRAFTS} from './continuation-workload-fixture.mjs';
const must=(v,m)=>{if(!v)throw Error(m);},hash=b=>createHash('sha256').update(b).digest('hex'),hex=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const fields=['schemaVersion','scope','route','fixtureRoot','profile','generation','priorPid','packageFingerprint','manifestSha256','expected','sessionId','planSha256','sourceSha256','sourcePid'];
async function fixedBytes(root,file,max){
 let current=path.parse(file).root;for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);must(!(await lstat(current)).isSymbolicLink(),'readback file links refused');}
 must(path.dirname(file)===root,'fixed readback profile file required');const handle=await open(file,'r');
 try{const info=await handle.stat();must(info.isFile()&&info.nlink===1&&info.size>0&&info.size<=max,'bounded single-link readback file required');const bytes=await handle.readFile();must(bytes.length===info.size,'readback file changed');return bytes;}finally{await handle.close();}
}
export async function readNativeCodeReadbackRequest({fixtureRoot,dataDir,generation}){
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));identifier(generation,'generation');
 const bytes=await fixedBytes(dataDir,path.join(dataDir,'code-readback-request.json'),65536),value=JSON.parse(bytes);
 must(value&&Object.keys(value).length===fields.length&&Object.keys(value).every(k=>fields.includes(k)),'closed Code readback request required');
 must(value.schemaVersion===1&&value.scope==='native-code-fresh-readback'&&['original-foundation','current-continuation'].includes(value.route),'fixed Code readback route required');
 must(value.fixtureRoot===fixtureRoot&&value.profile===dataDir&&value.generation===generation&&Number.isSafeInteger(value.priorPid)&&value.priorPid>0&&value.priorPid!==process.pid&&hex(value.packageFingerprint)&&hex(value.manifestSha256),'Code readback request binding mismatch');
 must(Array.isArray(value.expected)&&value.expected.length===5,'exact five Code draft owners required');
 for(const [i,d]of value.expected.entries()){
  const owner=CONTINUATION_LIFECYCLE_DRAFTS[i];must(d&&Object.keys(d).sort().join(',')==='projectId,taskId,text'&&d.projectId===owner.projectId&&d.taskId===owner.taskId&&typeof d.text==='string'&&Buffer.byteLength(d.text)<=16000,'fixed bounded Code draft owner required');
  if(value.route==='current-continuation')must(d.text===owner.text,'frozen continuation draft required');
 }
 if(value.route==='original-foundation')must(value.sessionId===null&&value.planSha256===null&&value.sourceSha256===null&&value.sourcePid===null,'original readback forbids continuation bindings');
 else must(typeof value.sessionId==='string'&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(value.sessionId)&&hex(value.planSha256)&&hex(value.sourceSha256)&&Number.isSafeInteger(value.sourcePid)&&value.sourcePid>0,'current readback source binding required');
 return{request:value,requestSha256:hash(bytes)};
}
export async function runNativeCodeReadbackHost({fixtureRoot,dataDir,generation,ownerCapability,input=process.stdin,output=process.stdout}){
 must(typeof ownerCapability==='string'&&ownerCapability.length>=16,'inherited Code readback capability required');
 const {request,requestSha256}=await readNativeCodeReadbackRequest({fixtureRoot,dataDir,generation});
 const emit=value=>output.write(JSON.stringify(value)+'\n');let command='',fault,resolve,reject;
 const admitted=new Promise((yes,no)=>{resolve=yes;reject=no;}),onData=b=>{command+=b.toString();if(command.length>5||!('read\n'.startsWith(command))){fault=Error('one fixed read command required');reject(fault);}else if(command==='read\n')resolve();};
 const onEnd=()=>{if(command!=='read\n'){fault=Error('fixed read command missing');reject(fault);}};
 input.on('data',onData);input.once('end',onEnd);
 let owner,adapter;
 try{
  emit({schemaVersion:1,kind:'code-readback-awaiting-read',pid:process.pid,generation,requestSha256});await admitted;if(fault)throw fault;
  let source;
  if(request.route==='current-continuation'){
   const bytes=await fixedBytes(dataDir,path.join(dataDir,'continuation-lifecycle-source.json'),1024*1024);must(hash(bytes)===request.sourceSha256,'current source observation changed');source=JSON.parse(bytes);
   must(hash(await fixedBytes(dataDir,path.join(dataDir,'benchmark-plan.json'),16384))===request.planSha256,'current source plan changed');
   must(source.pid===request.sourcePid&&source.sessionId===request.sessionId&&source.planSha256===request.planSha256&&source.profile===dataDir&&source.diagnostics?.elapsedMs===120000&&source.diagnostics.controllerStreamTasks===4&&source.diagnostics.providerRequests===0,'current source observation binding failed');
  }
  owner=await openFixtureController({fixtureRoot,dataDir,generation,ownerCapability,fixturePlan:'code-history-streams-v1',fixtureWorkload:'idle-code'});
  const proof=JSON.parse(await readFile(path.join(dataDir,'.rust-host-owner.json')));must(proof.pid===process.pid&&proof.generation===generation&&proof.dataDir===dataDir,'actual fresh Code controller ownership mismatch');
  adapter=createRustHostAdapter({controller:owner.controller,generation});const snapshot=adapter.snapshotRead();
  const drafts=request.expected.map(expected=>{const actual=snapshot.drafts.find(d=>d.taskId===expected.taskId);must(actual&&actual.projectId===expected.projectId&&actual.text===expected.text,'actual fresh Code draft mismatch: '+expected.taskId);return{projectId:actual.projectId,taskId:actual.taskId,text:actual.text,draftRevision:actual.draftRevision};});
  const streams=[];
  if(source){
   // The controller's fixture admission independently verifies the frozen corpus hashes.
   const corpus=JSON.parse(await readFile(path.join(fixtureRoot,'corpus/streams.json')));
   must(Array.isArray(source.observation?.streams)&&source.observation.streams.length===4,'four source streams required');
   for(let i=0;i<4;i++){
    const taskId=`fixture-stream-${i}`,bodyId=`runtime:stream-chat-${i}`;let text='',offset=0,record;
    do{record=owner.controller.readChatHistory({taskId,messageId:bodyId,offset,limit:1}).messages[0];must(record&&Number.isSafeInteger(record.textLength)&&record.textLength>=0&&record.textLength<=1048576&&typeof record.text==='string','bounded actual fresh stream required');text+=record.text;offset+=record.text.length;must(offset<=record.textLength&&(record.text.length>0||offset===record.textLength),'actual fresh stream stalled');}while(offset<record.textLength);
    const expected=`Synthetic stream ${i}\n`+corpus[i].events.filter(e=>e.atMs<=120000).map(e=>e.text).join(''),textSha256=hash(text);
    must(text===expected&&source.observation.streams.filter(s=>s.taskId===taskId&&s.bodyId===bodyId&&s.textSha256===textSha256).length===1,'actual source stream differs from frozen 120s corpus');streams.push({taskId,bodyId,textSha256,utf8Bytes:Buffer.byteLength(text),matchesFrozen:true});
   }
  }
  const providerRequests=owner.fixture.diagnostics().providerRequests;must(providerRequests===0,'providers refused');
  const drained=await adapter.close();await owner.close();let ownerReleased=false;try{await lstat(path.join(dataDir,'.rust-host-owner.json'));}catch(e){if(e.code==='ENOENT')ownerReleased=true;else throw e;}
  must(drained.persistenceDrained===true&&ownerReleased,'fresh Code persistence/owner cleanup unknown');if(fault)throw fault;
  emit({schemaVersion:1,kind:'code-readback-result',requestSha256,pid:process.pid,generation,profile:dataDir,packageFingerprint:request.packageFingerprint,priorPid:request.priorPid,route:request.route,sessionId:request.sessionId,planSha256:request.planSha256,realProviders:false,drafts,streams,providerRequests,cleanup:{persistenceDrained:true,ownerReleased:true}});
 }finally{input.off('data',onData);input.off('end',onEnd);await adapter?.close();await owner?.close();}
}
