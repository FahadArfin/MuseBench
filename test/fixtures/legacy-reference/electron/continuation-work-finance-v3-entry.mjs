// Explicit offline original-product fixture entry. A closed JSON receipt is
// never promoted directly: acquire and retain the original exclusive marker,
// recheck the full prepared inventory under that exact held marker, then open
// the ordinary controller/Work/Finance factories in main.mjs.
import {open,lstat,realpath,unlink} from 'node:fs/promises';
import path from 'node:path';
import {randomUUID,createHash} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import {admitElectronRunArtifactV3,boundedFixtureInput} from './continuation-code-v3-admission.mjs';
import {readElectronWorkFinanceBeforeLease} from './continuation-work-finance-v3-admission.mjs';
import {preparedElectronSession,verifyPreparedElectronWorkFinanceUnderLease} from '../src/compat/continuation-preparation-io-v3.mjs';
import {createPreparationV3Recipe,preparationV3Hash} from '../src/compat/continuation-preparation-v3.mjs';
import {validateMeasurementRunPlan} from '../src/compat/continuation-measurement-contract2.mjs';
import {fixturePath} from './rust-migration-fixture.mjs';

const must=(v,m)=>{if(!v)throw Error('Offline Work/Finance fixture: '+m);};
const sha=b=>createHash('sha256').update(b).digest('hex');
const identity=s=>({dev:String(s.dev),ino:String(s.ino),size:String(s.size),mtimeNs:String(s.mtimeNs),ctimeNs:String(s.ctimeNs)});
const same=(a,b)=>a.ino===b.ino&&a.size===b.size&&a.mtimeNs===b.mtimeNs&&a.ctimeNs===b.ctimeNs&&(a.dev==='0'||b.dev==='0'||a.dev===b.dev);
async function pinned(file,limit,expected){
 const bytes=await boundedFixtureInput(file,limit);if(expected)must(sha(bytes)===expected,'original control pin changed');
 const handle=await open(file,'r');try{const heldBytes=Buffer.alloc(bytes.length+1),read=await handle.read(heldBytes,0,heldBytes.length,0);must(read.bytesRead===bytes.length&&heldBytes.subarray(0,read.bytesRead).equals(bytes),'original control changed before retain');const stat=await handle.stat({bigint:true}),named=await lstat(file,{bigint:true});must(stat.isFile()&&stat.nlink===1n&&named.nlink===1n&&same(identity(stat),identity(named)),'original control identity changed');return{file,handle,identity:identity(stat),bytes};}catch(e){await handle.close();throw e;}
}
async function unchanged(record){const held=await record.handle.stat({bigint:true}),named=await lstat(record.file,{bigint:true});must(held.nlink===1n&&named.nlink===1n&&!named.isSymbolicLink()&&same(record.identity,identity(held))&&same(identity(held),identity(named)),'held original control changed');}
function blockedRuntime(){const blocked=()=>{throw Error('Execution is unavailable in the offline prepared fixture.');};return{snapshot:()=>({status:'unavailable',reason:'Offline original prepared fixture; execution disabled',binary:null,sdkVersion:'fixture',liveVerified:false,cleanup:'confirmed',permissionVerified:false,messages:[]}),statusSnapshot:()=>({status:'unavailable',cleanup:'confirmed'}),subscribe:()=>()=>{},disconnect:async()=>{},connect:blocked,send:blocked,decide:blocked,answerInput:blocked,steer:blocked,forkSession:blocked,compact:blocked};}

export async function admitElectronWorkFinanceEntry({root,profile,rawPlanSha256,environment=process.env}){
 const artifact=await admitElectronRunArtifactV3({root,profile,rawPlanSha256,profileKind:'work-finance'}),plan=artifact.plan;
 must(environment.MUSEBENCH_PROJECTS_DIR===path.join(profile,'workspaces'),'original prepared workspace root required');
 const home=path.join(root,'runtime-environment',plan.sessionId);
 must(environment.USERPROFILE===home&&environment.HOME===home&&environment.APPDATA===path.join(home,'Roaming')&&environment.LOCALAPPDATA===path.join(home,'Local'),'isolated sibling runtime environment required');
 must(!Object.entries(environment).some(([k,v])=>v&&/(?:TOKEN|SECRET|API_KEY|PASSWORD|CREDENTIAL)/i.test(k)),'credential-free fixture environment required');
 must(!environment.MUSEBENCH_DEV&&!environment.NODE_OPTIONS&&!environment.NODE_PATH,'release-safe runtime required');
 const input={fixtureRoot:root,dataDir:profile,sessionId:plan.sessionId,sourceSha256:plan.sourceSha256,finalSha256:plan.preparationSha256};
 const prepared=await readElectronWorkFinanceBeforeLease(input,plan);
 // Keep the original corpus meaning (manifest bytes and every pinned asset/case),
 // rather than silently reinterpreting corpusSha256 as the preparation recipe.
 const corpusBytes=await boundedFixtureInput(await fixturePath(root,'work-golden/manifest.json'),16*1024*1024);must(sha(corpusBytes)===plan.corpusSha256,'original golden corpus differs');
 const corpus=JSON.parse(corpusBytes);must(corpus.schemaVersion===1&&corpus.purpose==='synthetic-source-corpus-not-product-evidence'&&Array.isArray(corpus.assets)&&Array.isArray(corpus.cases)&&corpus.assets.length+corpus.cases.length<=4096,'original corpus shape differs');
 for(const entry of [...corpus.assets,...corpus.cases]){must(typeof entry.path==='string'&&!path.isAbsolute(entry.path)&&!entry.path.includes(':')&&!entry.path.split(/[\\/]/).some(v=>!v||v==='.'||v==='..')&&/^[a-f0-9]{64}$/.test(entry.sha256??''),'original corpus entry invalid');must(sha(await boundedFixtureInput(await fixturePath(root,'work-golden/'+entry.path),64*1024*1024))===entry.sha256,'original corpus entry changed');}
 const leaseFile=path.join(profile,'.rust-host-owner.json'),generation=randomUUID(),capability=randomUUID(),leaseBytes=Buffer.from(JSON.stringify({schemaVersion:1,generation,dataDir:profile,capability,pid:process.pid,sessionId:plan.sessionId,sourceSha256:plan.sourceSha256,finalSha256:plan.preparationSha256})+'\n');
 const handle=await open(leaseFile,'wx+');let leaseIdentity,closed=false,controller,work,finance,signature;
 const controls=[];
 const assertLease=async()=>{
  must(!closed,'original lease retired');const held=await handle.stat({bigint:true}),named=await lstat(leaseFile,{bigint:true});
  must(held.isFile()&&held.nlink===1n&&named.nlink===1n&&!named.isSymbolicLink()&&same(leaseIdentity,identity(held))&&same(identity(held),identity(named)),'original leased marker identity changed');
  const bytes=Buffer.alloc(leaseBytes.length+1),read=await handle.read(bytes,0,bytes.length,0);must(read.bytesRead===leaseBytes.length&&bytes.subarray(0,read.bytesRead).equals(leaseBytes),'original leased marker bytes changed');
  must(path.resolve(await realpath(profile))===path.resolve(profile),'original profile moved');return{handle,bytes:leaseBytes};
 };
 try{
  await handle.writeFile(leaseBytes);await handle.sync();leaseIdentity=identity(await handle.stat({bigint:true}));
  // The same authoritative chain/inventory checks run AFTER exclusive acquire.
  // Only the held marker above is admitted; no arbitrary lock file is exempted.
  const acquired=await verifyPreparedElectronWorkFinanceUnderLease(input,assertLease);must(isDeepStrictEqual(acquired.binding,prepared.binding)&&isDeepStrictEqual(acquired.inventory,prepared.inventory),'prepared source changed before exclusive handoff');
  for(const [file,limit,hash]of [[artifact.planFile,16384,rawPlanSha256],[path.join(profile,'continuation-preparation-v3-plan.json'),8192,prepared.binding.planSha256],[path.join(profile,'continuation-v3-finance-confirmed.json'),8192,plan.preparationSha256]])controls.push(await pinned(file,limit,hash));
 }catch(error){await handle.close();for(const control of controls)await control.handle.close();/* Retain a failed lease for investigation. */throw error;}
 const recipe=createPreparationV3Recipe();
 const workRows=()=>{const value=work.getState();must(!value.busy&&!value.error&&value.items.length===1000,'original Work source unavailable');const rows=value.items.map(i=>({id:i.id,title:i.title,kind:i.kind,projectId:i.projectId,taskId:i.taskId,documentVersion:i.documentVersion,documentRevision:i.documentRevision})).sort((a,b)=>a.id.localeCompare(b.id));for(const [index,row]of rows.entries()){const expected=recipe.work.items[index];must(row.id===expected.id&&row.title===expected.title&&row.kind===expected.kind&&row.documentVersion===2&&row.documentRevision===0&&typeof row.projectId==='string'&&typeof row.taskId==='string','original Work association differs');}return rows;};
 const financeState=()=>{const value=finance.snapshot();must(value.protectedStorage&&!value.configured&&!value.link&&!value.busy&&!value.error&&value.items.every(i=>i.source==='csv')&&value.accounts.every(a=>a.type==='imported')&&value.transactions.length===25000,'original protected Finance source unavailable');return value;};
 const assertCurrent=async supplied=>{must(!closed,'original source retired');if(supplied){validateMeasurementRunPlan(supplied);must(isDeepStrictEqual(supplied,plan),'original run plan replaced');}await assertLease();for(const control of controls)await unchanged(control);};
 const live={plan,planFile:artifact.planFile,planFileSha256:rawPlanSha256,planSha256:artifact.planSha256,profile,root,generation,prepared,
  async prepare(original){must(!controller&&original&&typeof original.getState==='function','original controller already bound');controller=original;await assertCurrent();},
  async bindSources(originalWork,originalFinance){must(controller&&!work&&!finance,'original sources already bound');work=originalWork;finance=originalFinance;signature=preparationV3Hash(workRows());const f=financeState();must(f.revision===3&&isDeepStrictEqual(f.budgets,{})&&preparationV3Hash([...f.transactions].sort((a,b)=>a.id<b.id?-1:a.id>b.id?1:0))===recipe.finance.rowsSha256,'original Finance corpus differs');await assertCurrent();},
  async verifyObservation(result){await assertCurrent();must(work&&finance&&preparationV3Hash(workRows())===signature,'original Work source changed');const financeNow=financeState();
   if(result.operation==='library-select-only')must(result.status==='unavailable'&&result.reason==='ordinary-saved-work-selection-opens-item-editor-not-select-only','original select-only is unavailable');
   if(result.operation?.startsWith('finance-')||result.owner==='finance'){
    const observed=result.observation;if(result.status==='observed')must(observed?.revision===financeNow.revision&&observed.month==='2026-11'&&observed.currency==='USD','original Finance observation differs');
    if(result.operation==='finance-budget'&&result.status==='observed')must(observed.category==='Measurement'&&observed.amountMinor===financeNow.budgets['USD:Measurement']&&observed.budgetMinor===observed.amountMinor,'original Finance budget differs');
   }
   if(result.operation==='library-scroll'){const row=workRows().find(r=>r.id===result.observation?.target?.id);must(row&&isDeepStrictEqual({id:row.id,title:row.title,kind:row.kind,projectId:row.projectId,taskId:row.taskId},result.observation.target),'original Work target differs');}return true;},
  async openBrowserSession(){await assertCurrent();return preparedElectronSession(root,prepared.binding,'reopen');},
  async phaseBinding(){
   await assertCurrent();const file=await fixturePath(root,'continuation-electron-owner-v3.json');
   must((await boundedFixtureInput(file+'.ready',0)).length===0,'original runner owner marker missing');
   const raw=await boundedFixtureInput(file,4096),owner=JSON.parse(raw);
   must(owner.schemaVersion===1&&owner.scope==='supervisor-owned-electron-root'&&owner.sessionId===plan.sessionId&&owner.planFileSha256===rawPlanSha256&&owner.pid===process.pid&&/^[1-9][0-9]{0,19}$/.test(owner.creationFileTimeUtc??''),'original runner root differs');
   const created=BigInt(owner.creationFileTimeUtc);must(created<=0xffffffffffffffffn,'original root creation bound');
   if(!controls.some(c=>c.file===file))controls.push(await pinned(file,4096,sha(raw)));
   await assertCurrent();await fixturePath(root,path.relative(root,path.join(profile,'continuation-phase-v3')));
   return {contractId:plan.contractId,contractSha256:plan.contractSha256,sessionId:plan.sessionId,target:'electron',phaseId:'phase-'+generation,planSha256:artifact.planSha256,planFileSha256:rawPlanSha256,sourceOwnerId:'source-'+generation,sourceGeneration:generation,sourcePid:process.pid,appOwnerId:'electron-'+generation,appGeneration:generation,appPid:process.pid,appCreatedAt:new Date(Number(created/10000n-11644473600000n)).toISOString()};
  },
  assertCurrent,
  async release(){await assertCurrent();await handle.close();for(const control of controls)await control.handle.close();await unlink(leaseFile);closed=true;},
 };
 return {root,profile,generation,controllerPlan:undefined,continuation:null,continuationV3:null,workFinanceV3:live,preloadPersonal:false,personalFixture:null,browserOrigins:[],networkDenied:[],networkAllowed:()=>false,runtimeFactory:blockedRuntime,discoverModels:async()=>[],prepare:original=>live.prepare(original)};
}
