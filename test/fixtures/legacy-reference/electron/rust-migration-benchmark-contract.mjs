import {readFile,lstat} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {fixturePath} from './rust-migration-fixture.mjs';
export const benchmarkSha256=bytes=>createHash('sha256').update(bytes).digest('hex');
const normalize=value=>Array.isArray(value)?value.map(normalize):value&&typeof value==='object'?Object.fromEntries(Object.keys(value).sort().map(key=>[key,normalize(value[key])])):value;
export function createBenchmarkPlan({generation,mode,kind}){
 if(typeof generation!=='string'||!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(generation))throw Error('Fixed benchmark generation must be a lower-case UUID.');
 if(!['native-code','mixed-webview'].includes(mode)||!['startup','interactive'].includes(kind))throw Error('Unsupported fixed benchmark mode/kind.');
 return{schemaVersion:2,id:'code-history-streams-benchmark-v2',generation,mode,kind,fixturePlan:'code-history-streams-v1',viewport:{width:1280,height:900},fonts:{uiFamily:'Segoe UI',uiSizePx:13,transcriptSizePx:14,monoFamily:'Consolas'},startupText:'Synthetic startup 🧭',historyInitialMessages:500,historyPrependAtMs:5000,historyPrependPageSize:100,phases:[{workload:'idle-code',durationMs:30000},{workload:'loaded-history',durationMs:30000},{workload:'streaming',durationMs:60000}],inputEveryMs:2000,streamSwitchEveryMs:10000,autoCloseDelayMs:4000};
}
export function validateBenchmarkPlan(plan){
 const expected=createBenchmarkPlan(plan??{});if(JSON.stringify(normalize(plan))!==JSON.stringify(normalize(expected)))throw Error('Benchmark plan must match the fixed schema and constants; arbitrary actions/unknown fields are forbidden.');return plan;
}
export async function readBenchmarkPlan({fixtureRoot,file}){
 if(typeof file!=='string'||!path.isAbsolute(file))throw Error('Absolute fixed benchmark plan path required.');
 const checked=await fixturePath(fixtureRoot,path.relative(fixtureRoot,file)),info=await lstat(checked);
 if(!info.isFile()||info.nlink!==1||info.size<1||info.size>16384)throw Error('Fixed benchmark plan must be a bounded unlinked regular file.');
 const bytes=await readFile(checked);if(bytes.length>16384)throw Error('Fixed benchmark plan grew beyond limit.');const plan=validateBenchmarkPlan(JSON.parse(bytes));return{plan,sha256:benchmarkSha256(bytes),file:checked};
}
export function validateBenchmarkReceipt(receipt,{plan,planSha256,pid,lastSequence='0'}){
 if(!receipt||receipt.schemaVersion!==1||receipt.generation!==plan.generation||receipt.planSha256!==planSha256||receipt.pid!==pid)throw Error('Benchmark receipt generation/plan/owned PID mismatch.');
 if(typeof receipt.sequence!=='string'||!/^(0|[1-9]\d*)$/.test(receipt.sequence)||BigInt(receipt.sequence)>18446744073709551615n||BigInt(receipt.sequence)<=BigInt(lastSequence))throw Error('Benchmark receipt sequence must advance as a u64 string.');
 if(!['startup-ready','running','complete','failed'].includes(receipt.status)||!['pending','confirmed','unknown'].includes(receipt.cleanup))throw Error('Invalid benchmark receipt status/cleanup.');
 if(receipt.status!=='failed'){
  if(receipt.readiness?.osInputVerified!==false||receipt.readiness?.renderedOrPrepainted!==true||receipt.readiness?.syntheticTextSha256!==benchmarkSha256(plan.startupText))throw Error('Benchmark readiness must prove only the fixed synthetic update/prepaint.');
  const display=receipt.display;if(!display||!Number.isFinite(display.logicalWidth)||display.logicalWidth<=0||!Number.isFinite(display.logicalHeight)||display.logicalHeight<=0||!Number.isFinite(display.scaleFactor)||display.scaleFactor<=0||typeof display.visible!=='boolean'||typeof display.focused!=='boolean')throw Error('Benchmark receipt lacks actual display/foreground evidence.');
  if(!Array.isArray(receipt.phases)||!Array.isArray(receipt.inputSamples)||!Array.isArray(receipt.missingCapabilities)||receipt.inputSamples.length>1000||receipt.phases.length>3)throw Error('Benchmark receipt arrays are missing or outside fixed bounds.');
 }
 return receipt;
}
