// Fixed finite observer/coordinator only. No incoming actions or executable plan fields.
import {open,readFile,lstat,rename,unlink} from 'node:fs/promises';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {validateFixtureProfile} from './rust-host.mjs';
import {revision} from '../shared/native-host-protocol.mjs';
const sha=value=>createHash('sha256').update(value).digest('hex');
const uuid=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const same=(a,b)=>Array.isArray(a)?Array.isArray(b)&&a.length===b.length&&a.every((v,i)=>same(v,b[i])):a&&typeof a==='object'?b&&typeof b==='object'&&!Array.isArray(b)&&Object.keys(a).length===Object.keys(b).length&&Object.keys(a).every(k=>Object.hasOwn(b,k)&&same(a[k],b[k])):a===b;
function expectedPlan(generation,mode,kind){return{schemaVersion:2,id:'code-history-streams-benchmark-v2',generation,mode,kind,fixturePlan:'code-history-streams-v1',viewport:{width:1280,height:900},fonts:{uiFamily:'Segoe UI',uiSizePx:13,transcriptSizePx:14,monoFamily:'Consolas'},startupText:'Synthetic startup 🧭',historyInitialMessages:500,historyPrependAtMs:5000,historyPrependPageSize:100,phases:[{workload:'idle-code',durationMs:30000},{workload:'loaded-history',durationMs:30000},{workload:'streaming',durationMs:60000}],inputEveryMs:2000,streamSwitchEveryMs:10000,autoCloseDelayMs:4000};}
async function noLinks(file){let current=path.parse(file).root;for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);try{const info=await lstat(current);if(info.isSymbolicLink()||info.isFile()&&info.nlink!==1)throw Error('Benchmark links and hardlinks are forbidden.');}catch(error){if(error.code!=='ENOENT')throw error;}}}
async function boundedRead(file,limit){await noLinks(file);const handle=await open(file,'r');try{const info=await handle.stat();if(!info.isFile()||info.nlink!==1||info.size>limit)throw Error('Benchmark file bound or link violation.');const bytes=Buffer.alloc(limit+1),{bytesRead}=await handle.read(bytes,0,bytes.length,0);if(bytesRead>limit)throw Error('Benchmark file bound exceeded.');return bytes.subarray(0,bytesRead);}finally{await handle.close();}}
export async function loadFixtureBenchmarkPlan({fixtureRoot,dataDir,benchmarkPlan,generation}){
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
 if(typeof benchmarkPlan!=='string'||!path.isAbsolute(benchmarkPlan)||benchmarkPlan.split(/[\\/]/).includes('..')||!uuid.test(generation))throw Error('Benchmark plan requires an absolute fixture path without traversal and UUID generation.');
 const relative=path.relative(fixtureRoot,benchmarkPlan);if(!relative||path.isAbsolute(relative)||relative==='..'||relative.startsWith('..'+path.sep))throw Error('Benchmark plan escapes fixture root.');
 const bytes=await boundedRead(benchmarkPlan,16384);let plan;try{plan=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));}catch{throw Error('Invalid benchmark plan JSON/UTF-8.');}
 if(plan.generation!==generation||!['native-code','mixed-webview'].includes(plan.mode)||!['startup','interactive'].includes(plan.kind)||!same(plan,expectedPlan(generation,plan.mode,plan.kind)))throw Error('Benchmark generation or fixed plan mismatch.');
 return{plan,planSha256:sha(bytes),fixtureRoot,dataDir};
}
export async function createFixtureBenchmarkCoordinator({definition,fixture,dataDir,generation,appPid,now=()=>performance.now(),automatic=true}){
 if(definition.dataDir!==dataDir||definition.plan.generation!==generation||!Number.isSafeInteger(appPid)||appPid<=0)throw Error('Benchmark owner identity mismatch.');
 const ownerFile=path.join(dataDir,'.rust-host-owner.json'),ownerBytes=await boundedRead(ownerFile,4096),owner=JSON.parse(ownerBytes);
 if(owner.schemaVersion!==1||owner.pid!==process.pid||owner.dataDir!==dataDir||owner.generation!==generation)throw Error('Benchmark requires a current host owner lease.');
 const target=path.join(dataDir,'benchmark-controller.json'),input=path.join(dataDir,'benchmark-receipt.json');
 let status='waiting',cleanup='pending',phase=null,phaseIndex=-1,phaseStartedAtMs=null,selectedTaskId=fixture.taskIds.history,loadedHistory=null,startedAt=null,readinessSequence=null,sequence=0n,timer=null,inProgress=null,stopped=false,closed=false,lastWrite=-Infinity,lastStreamIndex=0,lastStreamEpoch=0,lastClock=now(),error=null,lastObservation={selectedTaskId,streams:[]};
 const phases=[],missingCapabilities=[];
 const clock=()=>{const value=now();if(!Number.isFinite(value)||value<lastClock)throw Error('Benchmark monotonic clock moved backwards.');lastClock=value;return value;};
 const elapsed=()=>startedAt===null?0:Math.max(0,lastClock-startedAt);
 const snapshot=()=>({schemaVersion:1,generation,planSha256:definition.planSha256,appPid,pid:process.pid,sequence:String(sequence),status,cleanup,kind:definition.plan.kind,phase,phaseIndex,phaseStartedAtMs,elapsedMs:elapsed(),readinessObservedAtMs:startedAt,readinessSequence,selectedTaskId,taskIds:fixture.taskIds,phases:[...phases],controller:fixture.diagnostics(),observation:lastObservation,historyReadReceipt:loadedHistory,missingCapabilities:[...missingCapabilities],...(error?{error}:{})});
 async function write(){
  await validateFixtureProfile({fixtureRoot:definition.fixtureRoot,dataDir});if(!ownerBytes.equals(await boundedRead(ownerFile,4096)))throw Error('Benchmark host owner lease changed.');await noLinks(target);
  sequence++;const bytes=Buffer.from(JSON.stringify(snapshot())+'\n');if(bytes.length>65536)throw Error('Benchmark controller receipt bound exceeded.');
  const temp=path.join(dataDir,'.benchmark-controller-'+randomUUID()+'.tmp');const handle=await open(temp,'wx');
  try{const initial=await handle.stat();if(initial.nlink!==1)throw Error('Benchmark temporary hardlink refused.');await handle.writeFile(bytes);await handle.sync();const current=await handle.stat({bigint:true}),named=await lstat(temp,{bigint:true});
   // Node22 Windows lstat reports dev=0 while fstat reports the volume. Compare
   // exact bigint file IDs, and volume IDs whenever both APIs supply them.
   if(current.nlink!==1n||named.nlink!==1n||named.isSymbolicLink()||current.ino===0n||named.ino!==current.ino||named.dev!==0n&&current.dev!==0n&&named.dev!==current.dev)throw Error('Benchmark temporary identity changed.');await noLinks(target);await handle.close();await rename(temp,target);}finally{await handle.close().catch(()=>{});await unlink(temp).catch(e=>{if(e.code!=='ENOENT')throw e;});}
  lastWrite=lastClock;
 }
 async function enterPhase(index){phaseIndex=index;phase=definition.plan.phases[index].workload;const selected=await fixture.select(phase,{automatic:false});selectedTaskId=selected.taskId;if(phase==='loaded-history')loadedHistory=(await fixture.readLoadedHistory(600)).receipt;phaseStartedAtMs=clock()-startedAt;lastStreamIndex=0;lastStreamEpoch=0;}
 function validateReadiness(value){
  let validSequence=false;try{validSequence=revision(value.sequence)>0n;}catch{}
  if(value.schemaVersion!==1||value.generation!==generation||value.planSha256!==definition.planSha256||value.pid!==appPid||!validSequence||value.status!=='startup-ready'||value.readiness?.syntheticTextSha256!==sha(definition.plan.startupText)||value.readiness?.renderedOrPrepainted!==true||value.readiness?.osInputVerified!==false)throw Error('Benchmark readiness identity, sequence or milestone mismatch.');
 }
 async function step(){
  if(stopped||closed)throw Error('Benchmark coordinator stopped or closed.');clock();let changed=false;
  if(startedAt===null){let value;try{value=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(await boundedRead(input,256*1024)));}catch(error){if(error.code==='ENOENT'){if(lastClock-lastWrite>=1000)await write();return snapshot();}throw error;}
   validateReadiness(value);readinessSequence=value.sequence;startedAt=clock();status='running';changed=true;if(definition.plan.kind==='interactive')await enterPhase(0);
  }
  if(status==='running'){
   if(definition.plan.kind==='startup'){if(elapsed()>=4000){status='complete';changed=true;}}
   else{
    if(elapsed()-phaseStartedAtMs>=definition.plan.phases[phaseIndex].durationMs){if(phase==='streaming'){await fixture.advance(60000);if(lastStreamEpoch<5)missingCapabilities.push('One or more fixed chat-switch deadlines were missed.');}phases.push({workload:phase,startedAtMs:phaseStartedAtMs,endedAtMs:elapsed(),actualDurationMs:elapsed()-phaseStartedAtMs});if(phaseIndex===2){status='complete';changed=true;}else{await enterPhase(phaseIndex+1);changed=true;}}
    if(status==='running'&&phase==='streaming'){const phaseElapsed=elapsed()-phaseStartedAtMs;await fixture.advance(Math.min(60000,phaseElapsed));const epoch=Math.floor(phaseElapsed/10000),index=epoch%4;if(epoch>lastStreamEpoch+1&&!missingCapabilities.length)missingCapabilities.push('One or more fixed chat-switch deadlines were missed.');lastStreamEpoch=epoch;if(index!==lastStreamIndex){const selected=await fixture.selectStream(index);selectedTaskId=selected.taskId;lastStreamIndex=index;changed=true;}}
   }
  }
  lastObservation=fixture.benchmarkObservation?.()??{selectedTaskId,streams:[]};if(changed||lastClock-lastWrite>=1000)await write();return snapshot();
 }
 function tick(){if(stopped||closed)return Promise.reject(Error('Benchmark coordinator stopped or closed.'));if(inProgress)return inProgress;inProgress=step().catch(async failure=>{status='failed';error='Fixed fixture benchmark refused or failed.';clearInterval(timer);timer=null;try{await write();}catch{}throw failure;}).finally(()=>{inProgress=null;});return inProgress;}
 async function stop(){stopped=true;clearInterval(timer);timer=null;await inProgress?.catch(()=>{});}
 async function close(result='unknown'){if(closed)return;if(!['confirmed','unknown'].includes(result))throw Error('Invalid benchmark cleanup outcome.');await stop();closed=true;cleanup=result;status=status==='failed'?'failed':'closed';clock();await write();}
 await noLinks(target);if(automatic){timer=setInterval(()=>{void tick().catch(()=>{});},100);timer.unref();}
 return{tick,stop,close,diagnostics:snapshot};
}
