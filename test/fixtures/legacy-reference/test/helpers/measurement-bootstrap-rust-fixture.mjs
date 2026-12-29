// Real fixed Node source for the Rust protocol test. The parent record below is
// synthetic; this fixture cannot prove native process or Job authority.
import {register} from 'node:module';
import {mkdtemp,mkdir,writeFile,readFile,copyFile,realpath} from 'node:fs/promises';
import {randomUUID,randomBytes,createHash} from 'node:crypto';
import {pathToFileURL} from 'node:url';
import path from 'node:path';
import os from 'node:os';
import {encodeFrame} from '../../src/shared/native-host-protocol.mjs';
import {createMeasurementSchedule,createMeasurementRunPlan} from '../../src/compat/continuation-measurement-contract2.mjs';
register('./measurement-bootstrap-loader-hooks.mjs',import.meta.url);
const root=await realpath(await mkdtemp(path.join(os.tmpdir(),'musebench-native-exchange-'))),dataDir=path.join(root,'profiles','run');
process.stderr.write('Retained synthetic-parent bootstrap fixture: '+root+'\n');
await mkdir(dataDir,{recursive:true});await mkdir(path.join(root,'project'));await mkdir(path.join(root,'corpus'));
await writeFile(path.join(root,'.musebench-rust-pilot-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable Rust migration fixture',seed:20261105}));
const seed=path.resolve('artifacts/rust-migration-continuation/draft-diagnosis/f-bd277d2e');
for(const name of ['messages.json','streams.json'])await copyFile(path.join(seed,'corpus',name),path.join(root,'corpus',name));
const manifest=JSON.parse(await readFile(path.join(seed,'manifest.json'),'utf8'));await writeFile(path.join(root,'manifest.json'),JSON.stringify({...manifest,root}));
const schedule=createMeasurementSchedule({version:3,scope:'profile',measurementProfile:'diagnostic30s',profileId:'code-active120'}),pair=schedule.pairs.find(p=>p.kind==='interactive');
const plan=createMeasurementRunPlan(schedule,pair.id,{sessionId:randomUUID(),target:'native',sourceSha256:'1'.repeat(64),artifactSha256:'2'.repeat(64),corpusSha256:'3'.repeat(64),preparationSha256:'4'.repeat(64)});
const bytes=Buffer.from(JSON.stringify(plan)+'\n');await writeFile(path.join(root,'continuation-measurement-plan-v3.json'),bytes);
const generation=randomUUID(),capability=randomBytes(32).toString('hex');
await writeFile(path.join(dataDir,'.rust-profile-owner.json'),JSON.stringify({schemaVersion:1,generation,dataDir,capability,pid:process.pid}));
await writeFile(path.join(dataDir,'.musebench-pilot-owner.lock'),'');
const bootstrap={kind:'measurement.bootstrap',version:1,nonce:randomBytes(32).toString('base64url'),planBase64:bytes.toString('base64'),planSha256:createHash('sha256').update(bytes).digest('hex'),phaseId:'phase-'+randomUUID(),applicationOwner:{id:'synthetic-test-app',generation:'synthetic-test-generation',pid:process.pid,createdAt:'2026-11-09T00:00:00.000Z'}};
// Test-only metadata is consumed before the exclusive real bootstrap decoder.
await new Promise((resolve,reject)=>process.stdout.write(encodeFrame({kind:'test.fixture.prepared',generation,bootstrap}),error=>error?reject(error):resolve()));
process.env.MUSEBENCH_RUST_OWNER_CAPABILITY=capability;
const host=path.resolve('src/compat/rust-host.mjs');
process.argv=[process.execPath,host,'--fixture-root',root,'--data-dir',dataDir,'--generation',generation,'--protocol','2','--native-control','fixture','--fixture-plan','code-history-streams-v1','--fixture-workload','loaded-history','--measurement-source','native-owned-v1'];
await import(pathToFileURL(host).href);
