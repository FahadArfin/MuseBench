// Fixed synthetic integration fixture: no native owner or process identity authority.
import { register } from 'node:module';
import { mkdtemp, mkdir, writeFile, copyFile, readFile, realpath } from 'node:fs/promises';
import { randomUUID, createHash } from 'node:crypto';
import os from 'node:os';
import path from 'node:path';
register('./history-endpoint-loader.mjs', import.meta.url);
const {openFixtureController, createGuardedHistoryHostForTest} = await import('../../src/compat/rust-host.mjs');
const {createMeasurementSchedule, createMeasurementRunPlan} = await import('../../src/compat/continuation-measurement-contract2.mjs');
const {encodeFrame} = await import('../../src/shared/native-host-protocol.mjs');
const fixtureRoot = await realpath(await mkdtemp(path.join(os.tmpdir(), 'h3-paired-source-')));
process.stderr.write(`Retained synthetic H3 fixture: ${fixtureRoot}\n`);
const dataDir = path.join(fixtureRoot, 'profiles', 'run');
const corpus = path.join(fixtureRoot, 'corpus');
await mkdir(dataDir, {recursive:true});
await mkdir(corpus);
await mkdir(path.join(fixtureRoot, 'project'));
await writeFile(path.join(fixtureRoot, '.musebench-rust-pilot-fixture.json'), JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable Rust migration fixture',seed:20261105}));
const seed = path.resolve('artifacts/rust-migration-continuation/draft-diagnosis/f-bd277d2e');
for (const name of ['messages.json','streams.json']) await copyFile(path.join(seed,'corpus',name),path.join(corpus,name));
const original = JSON.parse(await readFile(path.join(seed,'manifest.json'),'utf8'));
await writeFile(path.join(fixtureRoot,'manifest.json'), JSON.stringify({...original,root:fixtureRoot}));
const schedule = createMeasurementSchedule({version:3,scope:'profile',measurementProfile:'diagnostic30s',profileId:'code-active120'});
const pair = schedule.pairs.find(x=>x.kind==='interactive');
const plan = createMeasurementRunPlan(schedule,pair.id,{sessionId:randomUUID(),target:'native',sourceSha256:'1'.repeat(64),artifactSha256:'2'.repeat(64),corpusSha256:'3'.repeat(64),preparationSha256:'4'.repeat(64)});
const bytes = Buffer.from(JSON.stringify(plan)+'\n');
await writeFile(path.join(fixtureRoot,'continuation-measurement-plan-v3.json'),bytes);
const generation = randomUUID();
const source = await openFixtureController({fixtureRoot,dataDir,generation,fixturePlan:'code-history-streams-v1',measurementSource:{plan,planFileSha256:createHash('sha256').update(bytes).digest('hex'),phaseId:'fixture-phase',applicationOwner:{id:'fixture-app',generation:'fixture-app-generation',pid:process.pid,createdAt:'2026-11-09T00:00:00.000Z'}}});
await source.sourceReady;
const state = source.controller.getState();
const task = state.tasks.find(x=>x.id===source.fixture.taskIds.history && x.projectId && state.projects.some(p=>p.id===x.projectId));
if (!task) throw Error('No actual source-owned project task');
const host = await createGuardedHistoryHostForTest({sourceHandle:source,generation,input:process.stdin,output:process.stdout});
if(process.argv.includes('--activity')){
 // Synthetic phase handoff for a transport test only. The real coordinator
 // owns the clock and stream cadence; these hashes confer no UI authority.
 const directory=path.join(dataDir,'continuation-phase-v3');
 const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
 const publish=async(kind,record)=>{const data=Buffer.from(JSON.stringify(record)+'\n');await writeFile(path.join(directory,kind+'.json'),data,{flag:'wx'});await writeFile(path.join(directory,kind+'.json.ready'),Buffer.alloc(0),{flag:'wx'});return data;};
 const armedBytes=await readFile(path.join(directory,'armed.json')),armed=JSON.parse(armedBytes);
 const uiReady=await publish('ui-ready',{schemaVersion:1,scope:armed.scope,kind:'ui-ready',binding:armed.binding,sequence:1,predecessorSha256:null,sourceReceiptSha256:digest(armedBytes),payload:{readinessReceiptSha256:'a'.repeat(64)}});
 let activeBytes;const deadline=Date.now()+5000;
 while(!activeBytes&&Date.now()<deadline){try{activeBytes=await readFile(path.join(directory,'active.json'));}catch(error){if(error.code!=='ENOENT')throw error;await new Promise(resolve=>setTimeout(resolve,10));}}
 if(!activeBytes)throw Error('Synthetic coordinator did not become active');
 await publish('ui-started',{schemaVersion:1,scope:armed.scope,kind:'ui-started',binding:armed.binding,sequence:2,predecessorSha256:digest(uiReady),sourceReceiptSha256:digest(activeBytes),payload:{phaseStartReceiptSha256:'b'.repeat(64),uiElapsedMs:0}});
}
// This one test-only frame precedes normal transport decoding, and is not proof of authority.
await new Promise((resolve,reject)=>process.stdout.write(encodeFrame({kind:'fixture.ready',generation,target:{projectId:task.projectId,taskId:task.id}}),error=>error?reject(error):resolve()));
process.stdin.once('end', async()=>{
  try { await host.close(); await source.close(); }
  catch (error) { process.stderr.write(`Fixture drain unconfirmed: ${error.message}`); process.exitCode=1; }
});
