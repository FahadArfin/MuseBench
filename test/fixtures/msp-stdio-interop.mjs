// Rust's interoperability test starts only this inert Node peer, never Muse.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {mkdtemp,readFile,rm,writeFile} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {EXPECTED_SCHEMA_FINGERPRINT,spawnMspConnection} from '@muse-code/sdk';
import {exchangeRustMsp} from '../../scripts/offline-muse-sandbox/rust-stdio.mjs';

import {childReply, childProbeArgs, childNotice, checkChildInterop} from './msp-stdio-children.mjs';
const self=fileURLToPath(import.meta.url);
const params={clientInfo:{name:'musebench_offline_probe',version:'1.0.0'},capabilities:{experimentalApi:true,userInputDialogs:false}};
const runtimeParams={clientInfo:{name:'musebench',version:'0.1.0'},capabilities:{experimentalApi:true,userInputDialogs:true,requestedCapabilities:['sessionMcp']}};
const result={
 experimentalApi:true,grantedCapabilities:[],museHome:'C:\\fixture',platformFamily:'windows',
 platformOs:'windows',schema:{version:1,fingerprint:EXPECTED_SCHEMA_FINGERPRINT},
 serverInfo:{name:'fixture-🔬',version:'1.4.14'},userAgent:'fixture'
};
const modelCatalog={
 providerId:'echo',profileId:null,source:'fakeCatalog',
 models:[{modelId:'fixture-model',displayLabel:'Fixture',description:null,providerId:'echo',profileId:null,
  cost:{input:'0.0100',output:'0.0',cached:'0.00000',currency:null},contextLimit:4096,outputLimit:null,
  releaseDate:null,isActive:false,isDefault:false,variants:'unknown'}]
};
const runtimeResult={...result,sandboxAvailability:'available',grantedCapabilities:['sessionMcp']};

const workspace='C:/disposable/test-project',sessionId='disposable-session';
const openWorkspace=path.resolve(os.tmpdir(),'musebench-inert-opening');
const commandId='019acc17-57c3-730f-a838-84c9ee44b1d9';
const permissionResult={profiles:[{profileId:':ask-me',reviewerAuthority:'human',available:true}]};
function accessReply(id,mode){
 if(id===2)return permissionResult;
 return{session:{sessionId:mode==='wrong-owner'?'different-session':sessionId,workspaceRoot:workspace,
  approvalMode:{mode:'onRequest'},permissionState:{profileId:':ask-me',reviewerAuthority:'human',reviewerAttached:false,
   axes:{filesystem:'sandboxed',network:mode==='open-network'?'open':'restricted',approval:'onRequest',reviewer:'human'}}}};
}

function openingReply(id,mode){
 if(mode.startsWith('resume-child'))return childReply(id,mode,openingReply(id,'resume'),sessionId);
 if(id===2)return permissionResult;
 if(id===5&&mode.startsWith('inventory'))return {servers:[{name:'fixture',source:'settings',transport:'stdio',oauth:'notSupported',command:'private-fixture'}]};
 const session={...accessReply(3,'access').session,status:'idle',workspaceRoot:openWorkspace};
 if(mode.startsWith('resume')){
  Object.assign(session,{status:'running',activeTurnId:'turn',providerId:'meta',modelId:'retained-model'});
  if(id===4){if(mode==='resume-changed-model')session.modelId='another';return {session};}
  const viewCursor='retained-12';
  return {session,viewCursor,pendingRequests:[{kind:'approval',approvalId:'review',viewCursor}],
   history:{mode:'snapshot',snapshot:{schemaVersion:1,viewCursor,state:{activeTurn:{turnId:mode==='resume-wrong-turn'?'foreign':'turn'},
    queuedTurns:[{turnId:'queued'}],items:[{kind:'agentMessage',revision:2,itemId:'saved',turnId:'turn',text:'Saved 🌙',status:'completed'}]}}}};
 }
 if(id===3)return {session,viewCursor:'',...(mode==='bad-echo'?{commandId:'other'}:{})};
 if(mode==='foreign-read')session.sessionId='other';
 return {session};
}

async function serve(capture,mode){
 const frames=[];
 for await(const line of createInterface({input:process.stdin,crlfDelay:Infinity})){
  frames.push(line);
  if(frames.length===1&&mode!=='idle'){
   const response={jsonrpc:'2.0',id:1,result:(['opening','resume','inventory'].includes(mode)||mode.startsWith('resume-child'))?runtimeResult:result};
   if(mode==='wrong-schema')response.result={...result,schema:{version:1,fingerprint:'sha256:'+'0'.repeat(64)}};
   const bytes=Buffer.from(JSON.stringify(response)+'\r\n');
   const split=bytes.indexOf(Buffer.from('🔬'))+1;
   process.stdout.write(bytes.subarray(0,split));
   await new Promise(resolve=>setImmediate(resolve));
   process.stdout.write(bytes.subarray(split));
  }else if((['opening','resume','inventory'].includes(mode)||mode.startsWith('resume-child')) && frames.length>=3){
   const {id}=JSON.parse(line);
   process.stdout.write(JSON.stringify({jsonrpc:'2.0',id,result:openingReply(id,mode)})+'\n');
  }else if(mode==='access' && frames.length>=3){
   const id=frames.length-1;
   assert.deepEqual(JSON.parse(line),{jsonrpc:'2.0',id,method:id===2?'permissionProfile/list':'session/read',params:id===2?{}:{sessionId}});
   process.stdout.write(JSON.stringify({jsonrpc:'2.0',id,result:accessReply(id,mode)})+'\n');
  }else if(frames.length===3&&mode.startsWith('models')){
   assert.deepEqual(JSON.parse(line),{jsonrpc:'2.0',id:2,method:'model/list',params:{}});
   process.stdout.write('{"jsonrpc":"2.0","method":"fixture/notice","params":{"text":"☕"}}\n');
   let payload={id:2,result:modelCatalog};
   if(mode==='models-error')payload={id:2,error:{code:-32010,message:'opaque',data:{kind:'capabilityRequired'}}};
   if(mode==='models-wrong-id')payload.id=3;
   if(mode==='models-invalid')payload.result={...modelCatalog,models:[{modelId:'missing-required-fields'}]};
   process.stdout.write(JSON.stringify({jsonrpc:'2.0',...payload})+'\n');
  }
 }
 await writeFile(capture,frames.join('\n')+'\n');
 if(mode==='unclean')process.exitCode=3;
}

async function nativeAccess(binary,options,mode,open=false){
 const inventory=mode.startsWith('inventory');
 const child=spawn(binary,mode.startsWith('resume-child')?childProbeArgs(mode,openWorkspace,commandId,sessionId):mode.startsWith('resume')?['--stdio-resume',openWorkspace,commandId,sessionId]:open?[inventory?'--stdio-inventory':'--stdio-open',openWorkspace,commandId]:['--stdio-access',sessionId,workspace],options);
 const exit=once(child,'close'),lines=[],timer=setTimeout(()=>child.kill(),5000);
 let receipt='';
 child.stderr.setEncoding('utf8').on('data',chunk=>{receipt+=chunk;});
 try{
  for await(const line of createInterface({input:child.stdout,crlfDelay:Infinity})){
   lines.push(line);const frame=JSON.parse(line);
   if(frame.method==='initialized')continue;
   const hello=open?{...runtimeResult,...(mode==='no-sandbox'?{sandboxAvailability:'unavailable'}:{}),...(mode==='no-session-mcp'?{grantedCapabilities:[]}:{}),...(mode==='resume-ephemeral'?{sessionDurability:'ephemeral'}:{})}:result;
   const reply=frame.id===1?hello:open?openingReply(frame.id,mode):accessReply(frame.id,mode);
   let bytes=JSON.stringify({jsonrpc:'2.0',id:frame.id,result:reply})+'\n';
   if(mode.startsWith('resume-child'))bytes=childNotice(frame.id,mode,bytes,sessionId);
   if(frame.id===5&&mode==='inventory-unsupported')bytes=JSON.stringify({jsonrpc:'2.0',id:5,error:{code:-32601,message:'Method not found'}})+'\n';
   if(frame.id===5&&mode==='inventory-revoked')bytes=JSON.stringify({jsonrpc:'2.0',method:'session/approvalModeChanged',params:{sessionId}})+'\n'+bytes;
   if(open&&frame.id===4&&mode==='changed')bytes=JSON.stringify({jsonrpc:'2.0',method:'session/permissionProfileChanged',params:{sessionId}})+'\n'+bytes;
   child.stdin.write(bytes);
   if(frame.id===(inventory||mode.startsWith('resume-child')?5:open?4:3))child.stdin.end();
  }
  const [code]=await exit;
  return{code,lines:lines.join('\n')+'\n',receipt:receipt?JSON.parse(receipt):null};
 }finally{clearTimeout(timer);if(child.exitCode===null&&!child.signalCode)child.kill();}
}

async function compare(binary){
 const dir=await mkdtemp(path.join(os.tmpdir(),'muse-msp-interop-'));
 const sdkCapture=path.join(dir,'sdk.ndjson'),nativeCapture=path.join(dir,'native.ndjson');
 // This protocol peer has no provider, project or credentials.
 const options={cwd:dir,windowsHide:true,stdio:['pipe','pipe','pipe']};
 const own=(exe,args)=>spawn(exe,args,options);
 const exchange=(mode,overrides={})=>exchangeRustMsp({
  spawnServer:()=>own(process.execPath,[self,'server',nativeCapture,mode]),
  spawnClient:()=>own(binary,[overrides.readModels?'--stdio-models':'--stdio']),...overrides
 });
 let sdk;
 try{
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'success'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(params);
  assert.equal(sdk.initializeResult.schema.fingerprint,EXPECTED_SCHEMA_FINGERPRINT);
  assert.equal((await sdk.close()).code,0);sdk=null;
  assert.deepEqual(await exchange('success'),{cliVersion:'matched',wire:'matched',initialized:true,close:'clean'});
  assert.equal(await readFile(nativeCapture,'utf8'),await readFile(sdkCapture,'utf8'));
  assert.deepEqual((await readFile(nativeCapture,'utf8')).trimEnd().split('\n').map(JSON.parse),[
   {jsonrpc:'2.0',id:1,method:'initialize',params},{jsonrpc:'2.0',method:'initialized'}
  ]);
  assert.deepEqual(await exchange('wrong-schema'),{cliVersion:'matched',wire:'fingerprint-mismatch',initialized:false,close:'unconfirmed'});
  assert.equal((await readFile(nativeCapture,'utf8')).trimEnd().split('\n').length,1);
  assert.deepEqual(await exchange('unclean'),{cliVersion:'matched',wire:'matched',initialized:true,close:'unclean'});
  const abort=new AbortController();
  const pending=exchange('idle',{signal:abort.signal});
  const timer=setTimeout(()=>abort.abort(),100);
  try{assert.equal((await pending).wire,'cancelled');}finally{clearTimeout(timer);}
  assert.equal((await exchange('idle',{initializeMs:150})).wire,'timed-out');
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'models'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(params);
  assert.deepEqual(await sdk.connection.request('model/list',{}),modelCatalog);
  assert.equal((await sdk.close()).code,0);sdk=null;
  const options={readModels:true};
  assert.deepEqual(await exchange('models',options),{cliVersion:'matched',wire:'matched',initialized:true,close:'clean',catalog:{source:'fakeCatalog',modelCount:1}});
  assert.equal(await readFile(nativeCapture,'utf8'),await readFile(sdkCapture,'utf8'));
  for(const [mode,wire] of [['models-error','remote-error'],['models-wrong-id','protocol-error'],['models-invalid','protocol-error']]){
   assert.deepEqual(await exchange(mode,options),{cliVersion:'matched',wire,initialized:true,close:'unconfirmed',catalog:null});
  }
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'access'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(params);
  assert.deepEqual(await sdk.connection.request('permissionProfile/list',{}),permissionResult);
  assert.deepEqual(await sdk.connection.request('session/read',{sessionId}),accessReply(3,'access'));
  assert.equal((await sdk.close()).code,0);sdk=null;
  const access=await nativeAccess(binary,{cwd:dir,windowsHide:true,stdio:['pipe','pipe','pipe']},'access');
  assert.equal(access.code,0);assert.equal(access.lines,await readFile(sdkCapture,'utf8'));
  assert.deepEqual(access.receipt,{askMeAvailable:true,matchesRestrictedPolicy:true,reviewerAttached:false});
  const widened=await nativeAccess(binary,{cwd:dir,windowsHide:true,stdio:['pipe','pipe','pipe']},'open-network');
  assert.equal(widened.code,0);assert.equal(widened.receipt.matchesRestrictedPolicy,false);
  const wrong=await nativeAccess(binary,{cwd:dir,windowsHide:true,stdio:['pipe','pipe','pipe']},'wrong-owner');
  assert.equal(wrong.code,10);assert.equal(wrong.receipt,null);
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'opening'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(runtimeParams);
  await sdk.connection.request('permissionProfile/list',{});
  const opened=await sdk.connection.command('session/start',{workspaceRoot:openWorkspace,permissionProfile:':ask-me',approvalMode:'onRequest'},{commandId,maxAttempts:1});
  await sdk.connection.request('session/read',{sessionId:opened.session.sessionId});
  assert.equal((await sdk.close()).code,0);sdk=null;
  const spawnOptions={cwd:dir,windowsHide:true,stdio:['pipe','pipe','pipe']};
  const verified=await nativeAccess(binary,spawnOptions,'opening',true);
  assert.equal(verified.code,0);assert.equal(verified.lines,await readFile(sdkCapture,'utf8'));
  assert.deepEqual(verified.receipt,{askMeAvailable:true,matchesRestrictedPolicy:true,reviewerAttached:false});
  for(const mode of ['bad-echo','foreign-read','changed','no-sandbox','no-session-mcp']){
   const outcome=await nativeAccess(binary,spawnOptions,mode,true);
   if(mode==='changed'){assert.equal(outcome.code,0);assert.equal(outcome.receipt.matchesRestrictedPolicy,false);}
   else {assert.equal(outcome.code,10);assert.equal(outcome.receipt,null);}
   if(mode==='no-sandbox'||mode==='no-session-mcp')assert.ok(!outcome.lines.includes('"session/start"'));
  }
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'resume'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(runtimeParams);
  await sdk.connection.request('permissionProfile/list',{});
  await sdk.connection.command('session/resume',{sessionId,excludeItems:false,history:'snapshot'},{commandId,maxAttempts:1});
  await sdk.connection.request('session/read',{sessionId});
  assert.equal((await sdk.close()).code,0);sdk=null;
  const restored=await nativeAccess(binary,spawnOptions,'resume',true);
  assert.equal(restored.code,0);assert.equal(restored.lines,await readFile(sdkCapture,'utf8'));
  assert.equal(restored.receipt.matchesRestrictedPolicy,true);
  for(const mode of ['resume-wrong-turn','resume-changed-model','resume-ephemeral']){
   const outcome=await nativeAccess(binary,spawnOptions,mode,true);
   assert.equal(outcome.code,10);assert.equal(outcome.receipt,null);
   if(mode==='resume-ephemeral')assert.ok(!outcome.lines.includes('"session/resume"'));
  }
  sdk=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,'inventory'],cwd:dir,shutdownTimeoutMs:5000});
  sdk=await sdk.initialize(runtimeParams);
  await sdk.connection.request('permissionProfile/list',{});
  await sdk.connection.command('session/start',{workspaceRoot:openWorkspace,permissionProfile:':ask-me',approvalMode:'onRequest'},{commandId,maxAttempts:1});
  await sdk.connection.request('session/read',{sessionId});await sdk.connection.request('mcpServer/list',{sessionId});
  assert.equal((await sdk.close()).code,0);sdk=null;
  const page=await nativeAccess(binary,spawnOptions,'inventory',true);
  assert.equal(page.code,0);assert.equal(page.lines,await readFile(sdkCapture,'utf8'));assert.deepEqual(page.receipt,{supported:true,serverCount:1,omitted:0});
  assert.deepEqual((await nativeAccess(binary,spawnOptions,'inventory-unsupported',true)).receipt,{supported:false});
  assert.equal((await nativeAccess(binary,spawnOptions,'inventory-revoked',true)).code,10);
  await checkChildInterop({binary,spawnOptions,self,dir,sdkCapture,runtimeParams,commandId,sessionId,nativeAccess});
 }finally{if(sdk)await sdk.close();await rm(dir,{recursive:true,force:true});}
}

const [mode,arg,kind]=process.argv.slice(2);
if(mode==='server')await serve(arg,kind);
else if(mode==='compare')await compare(arg);
