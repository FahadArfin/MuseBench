// Private, marked-fixture preparation. Never imported by ordinary product startup.
// Preparation runs before the measured application and closes the single writer.
import {readFile,writeFile,lstat,readdir,open} from 'node:fs/promises';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {fixturePath} from '../../electron/rust-migration-fixture.mjs';
import {verifyFilesBounded} from '../../scripts/rust-pilot-artifact.mjs';
import {sameSourceFileIdentity} from './continuation-source-binding.mjs';
import {openFixtureController,validateFixtureProfile} from './rust-host.mjs';
import {createWorkService} from '../work/index.mjs';
import {createWorkDocument} from '../shared/work-documents.mjs';
import {financeSummary} from '../shared/finance-model.mjs';

export function canonicalContinuationValue(value){if(Array.isArray(value))return value.map(canonicalContinuationValue);if(value&&typeof value==='object')return Object.fromEntries(Object.keys(value).sort().map(key=>[key,canonicalContinuationValue(value[key])]));return value;}
export const continuationHash=value=>createHash('sha256').update(typeof value==='string'||Buffer.isBuffer(value)?value:JSON.stringify(canonicalContinuationValue(value))).digest('hex');
const must=(value,message)=>{if(!value)throw Error(message);};
export const CONTINUATION_WORKLOADS=Object.freeze(['code','work-library','work-editor','work-encoding','finance','personal']);
export const CONTINUATION_COUNTS=Object.freeze({work:200,finance:10000,history:10000,historyWindow:600});
export const CONTINUATION_INPUT_TEXT=Object.freeze({startup:'Continuation startup 🧭','code-draft':'Continuation saved Code draft','library-query':'Synthetic library 00','editor-title':'Continuation edited design','encoding-edit':'Continuation encoding design','finance-query':'Synthetic transaction 99','personal-type':'Continuation local personal'});
export const CONTINUATION_LIFECYCLE_DRAFTS=Object.freeze(Array.from({length:5},(_,i)=>Object.freeze({taskId:i===0?'fixture-history':`fixture-stream-${i-1}`,projectId:i===0?'fixture-project-history':`fixture-project-stream-${i-1}`,text:i===0?'Continuation close draft 🌙':`Continuation stream ${i-1} café 漢字 🌐`})));
export const CONTINUATION_LIFECYCLE_INPUT=Object.freeze(Object.fromEntries([['lifecycle-draft-history','Continuation history café 漢字 🌐'],...Array.from({length:4},(_,i)=>[`lifecycle-draft-${i}`,CONTINUATION_LIFECYCLE_DRAFTS[i+1].text]),['lifecycle-close-draft',CONTINUATION_LIFECYCLE_DRAFTS[0].text]]));
export function continuationLifecycleActions(){
 const names=[['lifecycle-history',0],['lifecycle-draft-history',2000],...Array.from({length:4},(_,i)=>[[`lifecycle-stream-${i}`,10000+i*15000],[`lifecycle-draft-${i}`,12000+i*15000]]).flat(),['lifecycle-hide',74000],['lifecycle-return',90000],['lifecycle-close-draft',120000]];
 return names.map(([operation,atMs],i)=>({id:`code-lifecycle-${i+1}`,operation,atMs}));
}
export function continuationInputText(operation){return CONTINUATION_INPUT_TEXT[operation]??CONTINUATION_LIFECYCLE_INPUT[operation];}
export const CONTINUATION_ENCODER=Object.freeze({width:1280,height:720,fps:24,videoCodec:'libx264',audioCodec:'aac',preset:'veryfast',crf:22,audioBitrate:192000,settings:{aspectRatio:'16:9',resolution:720,fps:24,quality:'balanced',burnCaptions:true,range:{start:0,end:900000}}});
export const FINANCE_IMPORT=Object.freeze({currency:'USD',accountName:'Continuation synthetic transactions',columns:{date:'date',description:'merchant',amount:'amount'},positive:'income'});
export const fixtureItemId=index=>`20261106-0000-4000-8000-${String(index).padStart(12,'0')}`;
export const fixtureTitle=index=>`Synthetic library ${String(index).padStart(4,'0')}`;
export function continuationDocument(index){
 const kind=['design','image','slides','document','video','motion'][index%6];
 const source=createWorkDocument(kind,{id:fixtureItemId(index),title:fixtureTitle(index),now:'2026-11-06T00:00:00.000Z'}),ids=new Map();
 // Source factories allocate UUIDs for internal nodes. Bind every occurrence to
 // a deterministic equivalent before source validation/persistence on both sides.
 const bytes=JSON.stringify(source).replace(/[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}/g,id=>{if(id===source.id)return id;if(!ids.has(id))ids.set(id,`node-${index}-${ids.size}`);return ids.get(id);});
 return JSON.parse(bytes);
}
const actionNames={code:['code-history','code-draft','code-save'], 'work-library':['library-open','library-query','library-select'], 'work-editor':['editor-open','editor-title','editor-undo','editor-redo','editor-save','editor-reopen'], 'work-encoding':['encoding-open','encoding-export','encoding-edit','encoding-wait'],finance:['finance-open','finance-query','finance-budget','finance-summary'],personal:['personal-chat','personal-type','personal-collections','personal-meta','personal-chat-return']};
export function continuationActions(workload,kind='interactive'){
 must(CONTINUATION_WORKLOADS.includes(workload)&&['startup','interactive','lifecycle120s'].includes(kind),'unknown continuation workload/kind');
 if(kind==='lifecycle120s'){must(workload==='code','lifecycle120s requires actual Code');return continuationLifecycleActions();}
 return kind==='startup'?[]:actionNames[workload].map((operation,index)=>({id:`${workload}-${index+1}`,operation,atMs:index*2000}));
}
export function validateContinuationPlan(plan,target){
 must(plan?.schemaVersion===2&&plan.scope==='current-continuation'&&plan.providers===false,'version 2 isolated continuation plan required');
 must(['native','electron'].includes(plan.target)&&(!target||plan.target===target),'continuation target mismatch');
 must(/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(plan.sessionId),'invalid continuation session');
 for(const field of ['sourceSha256','artifactSha256','corpusSha256','preparationSha256'])must(/^[a-f0-9]{64}$/.test(plan[field]),`invalid ${field}`);
 must(CONTINUATION_WORKLOADS.includes(plan.workload)&&['startup','interactive','lifecycle120s'].includes(plan.kind)&&plan.durationMs===(plan.kind==='startup'?0:plan.kind==='lifecycle120s'?120000:30000)&&(plan.kind!=='lifecycle120s'||plan.workload==='code'),'invalid fixed workload duration');
 must(plan.startupText==='Continuation startup 🧭'&&plan.corpusRelative==='work-golden','invalid fixed corpus/startup text');
 must(JSON.stringify(plan.actions)===JSON.stringify(continuationActions(plan.workload,plan.kind)),'reordered or modified fixed actions');
 must(JSON.stringify(plan.counts)===JSON.stringify(CONTINUATION_COUNTS)&&JSON.stringify(plan.viewport)===JSON.stringify({width:1200,height:850}),'invalid source capacity or viewport');
 must(JSON.stringify(plan.encoderSettings)===JSON.stringify(CONTINUATION_ENCODER),'encoder settings do not match the source renderer');
 must(plan.inputAuthority==='external-owned-windows-input'&&plan.preparationFile==='continuation-preparation.json','unsupported input/preparation authority');
 return plan;
}
// Both shells use the same marked-profile reader. Concurrent reads finish and
// release their handles before the original controller or Work service starts.
async function verifyClosedPreparationMember(fixtureRoot, dataDir, member) {
 const {relative, bytes, sha256} = member;
 must(typeof relative === 'string' && relative.length > 0 && !path.isAbsolute(relative)
   && !relative.split(/[\\/]/).some(part => part === '..' || part === '.' || !part), 'invalid prepared file');
 must(Number.isSafeInteger(bytes) && bytes >= 0 && bytes <= 256 * 1024 * 1024
   && /^[a-f0-9]{64}$/.test(sha256), 'invalid prepared file size or digest');
 const name = await fixturePath(fixtureRoot, path.relative(fixtureRoot, path.join(dataDir, relative)));
 const before = await lstat(name, {bigint:true});
 const same = stat => stat.isFile() && stat.nlink === 1n && stat.size === BigInt(bytes)
   && sameSourceFileIdentity(stat, before) && stat.mtimeNs === before.mtimeNs && stat.ctimeNs === before.ctimeNs;
 const changed = 'prepared store changed: ' + relative;
 must(same(before), changed);
 const input = await open(name, 'r');
 try {
  must(same(await input.stat({bigint:true})), changed);
  const digest = createHash('sha256');
  const buffer = Buffer.allocUnsafe(Math.min(bytes, 128 * 1024));
  let offset = 0;
  while (offset < bytes) {
   const {bytesRead} = await input.read(buffer, 0, Math.min(buffer.length, bytes - offset), offset);
   must(bytesRead > 0, changed);
   digest.update(buffer.subarray(0, bytesRead));
   offset += bytesRead;
  }
  must(digest.digest('hex') === sha256 && same(await input.stat({bigint:true}))
    && same(await lstat(name, {bigint:true})), changed);
 } finally {
  await input.close();
 }
}

export async function readContinuationPlan({fixtureRoot,dataDir,file,target}){
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
 must(path.resolve(file)===path.join(dataDir,'benchmark-plan.json'),'fixed continuation plan path required');
 const bytes=await readFile(await fixturePath(fixtureRoot,path.relative(fixtureRoot,file)));must(bytes.length<=16384,'continuation plan exceeds byte bound');
 const plan=validateContinuationPlan(JSON.parse(bytes),target);
 const preparedBytes=await readFile(await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,plan.preparationFile))));
 must(continuationHash(preparedBytes)===plan.preparationSha256,'preparation receipt hash changed');
 const preparation=JSON.parse(preparedBytes);must(preparation.schemaVersion===1&&preparation.closed===true&&preparation.profile===dataDir&&Array.isArray(preparation.ownerReceipts)&&preparation.ownerReceipts.length>=2&&preparation.ownerReceipts.every(r=>r.status==='closed')&&Array.isArray(preparation.files)&&preparation.files.length>0,'prelaunch owners were not closed');
 must(preparation.files.length <= 4096, 'preparation inventory exceeds bound');
 await verifyFilesBounded(preparation.files, member => verifyClosedPreparationMember(fixtureRoot, dataDir, member));
 return {plan,planSha256:continuationHash(bytes),preparation,file};
}
export function observeWorkLibrary(work){
 const state=work.getState();must(!state.error&&!state.busy,'Work library unavailable or busy');
 const items=state.items.map(({id,title,kind})=>({id,title,kind})).sort((a,b)=>a.id.localeCompare(b.id));
 return {count:items.length,itemsSha256:continuationHash(items),items};
}
export function observeContinuationEditorTarget(item,saved){
 const expected=continuationDocument(0),itemId=fixtureItemId(0),expectedHash=continuationHash(expected);
 must(item?.id===itemId&&item.title===fixtureTitle(0)&&item.kind==='design'&&saved?.revision===0&&saved.document?.id===itemId&&saved.document.title===fixtureTitle(0)&&saved.document.kind==='design'&&continuationHash(saved.document)===expectedHash,'prepared Editor target readback mismatch');
 return {itemId,kind:'design',revision:saved.revision,documentSha256:expectedHash};
}
export function observeFinance(finance){
 const state=finance.snapshot();must(!state.error&&!state.busy&&state.protectedStorage===true,'protected Finance store unavailable');
 const rows=state.transactions.map(({id,date,merchant,amountMinor,currency,category,flow,pending})=>({id,date,merchant,amountMinor,currency,category,flow,pending})).sort((a,b)=>a.id.localeCompare(b.id));
 return {count:rows.length,rowsSha256:continuationHash(rows),currency:'USD',summary:financeSummary(state,{month:'2026-11',currency:'USD'}),budgets:state.budgets,revision:state.revision};
}
export async function prepareContinuationFinance({finance,csv}){
 must(finance.snapshot().transactions.length===0,'refusing to replace existing Finance data');
 const preview=finance.previewCsv(csv,FINANCE_IMPORT,'finance.csv');must(preview.rows===CONTINUATION_COUNTS.finance&&preview.added===CONTINUATION_COUNTS.finance,'Finance corpus count mismatch');
 await finance.command({type:'importCommit',id:preview.id});return observeFinance(finance);
}
export async function prepareContinuationProfile({fixtureRoot,dataDir,workload='code',mediaSource,fixturePreparationSourcePolicy}={}){
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));must(CONTINUATION_WORKLOADS.includes(workload),'unsupported preparation workload');
 const entries=await readdir(dataDir);must(entries.length===0,'preparation requires a fresh empty direct profile');
 must(fixturePreparationSourcePolicy===undefined||fixturePreparationSourcePolicy==='guarded-code-v3'&&workload==='code'&&mediaSource===undefined,'unsupported fixed source preparation');
 const owner=await openFixtureController({fixtureRoot,dataDir,generation:randomUUID(),fixturePlan:'code-history-streams-v1',fixtureWorkload:'loaded-history',...(fixturePreparationSourcePolicy?{fixturePreparationSourcePolicy}:{})});
 const ownerReceipts=[];let work,studio,observed,failure,media;
 try{
  const history=await owner.fixture.readLoadedHistory(600);must(history.messages.length===600,'history was not loaded from the source controller');
  work=await createWorkService({dataDir:path.join(dataDir,'work'),projectsDir:path.join(dataDir,'workspaces'),runtime:{snapshot:()=>({status:'unavailable',cleanup:'confirmed'}),subscribe:()=>()=>{},disconnect:async()=>{},connect:async()=>{throw Error('providers forbidden');},send:async()=>{throw Error('providers forbidden');}}});
  // The actual service supports 200 items. Never fabricate a 10k manifest.
  for(let i=CONTINUATION_COUNTS.work-1;i>=0;i--){
   const document=continuationDocument(i);await work.createDocument({kind:document.kind,document});
  }
  const library=observeWorkLibrary(work);must(library.count===200,'source library preparation incomplete');
  let editorTarget;
  for(const item of library.items){const saved=await work.readWorkDocument(item.id);must(saved.document.id===item.id&&saved.document.title===item.title&&saved.revision===0,'source document readback mismatch');if(item.id===fixtureItemId(0))editorTarget=observeContinuationEditorTarget(item,saved);}
  must(editorTarget,'prepared Editor target was not among the 200 source readbacks');
  if(workload==='work-encoding'){
   must(mediaSource?.relative==='work-golden/assets/source-video.mp4'&&/^[a-f0-9]{64}$/.test(mediaSource.sha256),'sealed actual source video required');const sourceFile=await fixturePath(fixtureRoot,mediaSource.relative);must(continuationHash(await readFile(sourceFile))===mediaSource.sha256,'source video hash changed');
   const {createDesktopWorkStudio}=await import('../../electron/work-studio.mjs'),{prepareWorkMediaVideo,canonicalWorkMediaDocument}=await import('../../scripts/rust-work-media-runtime-probe.mjs');
   studio=await createDesktopWorkStudio({dataDir:path.join(dataDir,'work','studio'),work,mediaCapabilities:{mp4:false,gif:false}});
   const document=await prepareWorkMediaVideo({work,studio,itemId:fixtureItemId(4),sourceFile});media={sourceAssetSha256:mediaSource.sha256,documentSha256:continuationHash(canonicalWorkMediaDocument(document)),revision:document.revision};
  }
  observed={history:{count:owner.controller.readChatHistory({taskId:'fixture-history',limit:1}).total,loadedIds:history.receipt.loadedIds,contentSha256:history.receipt.loadedContentSha256},library:{count:library.count,itemsSha256:library.itemsSha256},editorTarget,media:media??null,finance:{status:'requires-target-protected-prelaunch-owner',count:10000},limits:{work10000:'unverified-source-capacity-is-200',source:'src/work/index.mjs'}};
 }catch(error){failure=error;}
 for(const [name,close]of [...(studio?[['studio',()=>studio.close()]]:[]),['work',()=>work?.close()],['controller',()=>owner.close()]])try{await close();ownerReceipts.push({name,status:'closed'});}catch(error){ownerReceipts.push({name,status:'unknown',error:error.message});failure??=error;}
 if(failure)throw failure;
 const files=[];
 async function walk(relative=''){for(const name of await readdir(path.join(dataDir,relative))){const rel=path.join(relative,name),file=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,rel))),info=await lstat(file);must(!info.isSymbolicLink(),'linked preparation file');if(info.isDirectory())await walk(rel);else{must(info.isFile()&&info.nlink===1,'prepared store is not a single-link regular file');files.push({relative:rel,bytes:info.size,sha256:continuationHash(await readFile(file))});}}}
 await walk();files.sort((a,b)=>a.relative.localeCompare(b.relative));
 const receipt={schemaVersion:1,scope:'source-backed-prelaunch-not-runtime-evidence',profile:dataDir,closed:true,ownerReceipts,observed,files};
 const bytes=JSON.stringify(receipt)+'\n';await writeFile(path.join(dataDir,'continuation-preparation.json'),bytes,{flag:'wx'});
 return {receipt,sha256:continuationHash(bytes)};
}

export async function incorporateProtectedPreparation({fixtureRoot,dataDir,expectedSha256,result,preparePlanSha256}){
 ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
 const receiptFile=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,'continuation-preparation.json'))),priorBytes=await readFile(receiptFile);must(continuationHash(priorBytes)===expectedSha256,'preparation changed during protected owner');
 must(result?.schemaVersion===1&&result.planSha256===preparePlanSha256&&['native','electron'].includes(result.target)&&result.owner?.name==='finance-preparer'&&result.owner.status==='closed'&&result.observed?.count===10000,'protected owner result missing/unknown');
 const receipt=JSON.parse(priorBytes);must(!receipt.ownerReceipts.some(r=>r.name==='finance-preparer'),'protected preparation already incorporated');
 const relative=result.target==='electron'?'work/finance/finance.bin':'finance/finance.bin',file=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,relative))),info=await lstat(file);must(info.isFile()&&info.nlink===1&&!info.isSymbolicLink(),'protected store file invalid');
 receipt.files.push({relative,bytes:info.size,sha256:continuationHash(await readFile(file))});receipt.files.sort((a,b)=>a.relative.localeCompare(b.relative));receipt.ownerReceipts.push(result.owner);receipt.observed.finance=result.observed;
 const bytes=JSON.stringify(receipt)+'\n';await writeFile(receiptFile,bytes);return{receipt,sha256:continuationHash(bytes)};
}

export function validateContinuationSemantic(workload,value,{actions,preparation}={}){
 must(value&&typeof value==='object'&&!Array.isArray(value)&&value.workload===workload,'malformed workload semantics');
 must(JSON.stringify(value.actionIds)===JSON.stringify((actions??[]).map(a=>a.id)),'incomplete or reordered action observations');
 const lifecycle=actions?.some(a=>a.operation==='lifecycle-close-draft')===true;
 must((lifecycle?Number.isSafeInteger(value.pending)&&value.pending>=0:value.pending===0)&&value.unknown===false,'pending or unknown workload state');
 const hash=(v,name)=>must(/^[a-f0-9]{64}$/.test(v),`invalid ${name}`);
 if(workload==='code'){must(value.selectedTaskId==='fixture-history'&&value.retainedCount===10000&&value.loadedIds?.length===600&&new Set(value.loadedIds).size===600,'incorrect actual Code history');hash(value.contentSha256,'history hash');must(Number.isSafeInteger(value.draftRevision)&&value.draftRevision>=0&&typeof value.draftText==='string','invalid actual draft');if(preparation)must(value.contentSha256===preparation.observed.history.contentSha256,'history content differs from prepared source');}
 if(lifecycle){must(value.lifecycle===true&&value.hiddenRouteObserved===true&&Array.isArray(value.drafts)&&value.drafts.length===5,'actual lifecycle owners/hidden route missing');for(const expected of CONTINUATION_LIFECYCLE_DRAFTS){const actual=value.drafts.filter(d=>d.taskId===expected.taskId);must(actual.length===1&&actual[0].projectId===expected.projectId&&actual[0].text===expected.text,'lifecycle exact retained draft mismatch');}}
 else if(workload==='work-library'){must(value.count===200&&value.query==='Synthetic library 00'&&Array.isArray(value.visibleIds)&&value.visibleIds.length>0&&value.visibleIds.includes(fixtureItemId(0))&&value.visibleIds.every(id=>Array.from({length:100},(_,i)=>fixtureItemId(i)).includes(id))&&new Set(value.visibleIds).size===value.visibleIds.length&&value.filteredCount===100&&value.selectedId===fixtureItemId(0)&&value.openedItemId===fixtureItemId(0)&&value.editorReady===true,'incorrect source Work library semantics');hash(value.itemsSha256,'library hash');if(preparation)must(value.itemsSha256===preparation.observed.library.itemsSha256,'library differs from source readback');}
 else if(workload==='work-editor'){must(value.itemId===fixtureItemId(0)&&value.title==='Continuation edited design'&&value.dirty===false&&value.reopened===true&&value.revisionDelta>=1,'incorrect actual editor state');hash(value.documentSha256,'document hash');must(Array.isArray(value.assetHashes),'asset hashes required');}
 else if(workload==='work-encoding'){must(value.completedExports===1&&value.width===1280&&value.height===720&&value.fps===24&&value.decoded===true&&value.seekVerified===true&&value.audioVerified===true&&value.durationSeconds>0&&value.jobsRemaining===0&&value.editedItemId===fixtureItemId(0)&&value.editedTitle==='Continuation encoding design','incomplete encoded output/editor mutation');hash(value.planSha256,'render plan hash');hash(value.sourceSha256,'source hash');hash(value.editedDocumentSha256,'edited document hash');}
 else if(workload==='finance'){must(value.count===10000&&value.currency==='USD'&&value.budgetMinor===250000&&value.summary&&value.revisionDelta===1,'incorrect actual Finance state');hash(value.rowsSha256,'transaction hash');}
 else if(workload==='personal'){must(JSON.stringify(value.pages)===JSON.stringify(['chat','collections','meta','chat'])&&value.text==='Continuation local personal'&&value.visibleCount===1&&value.retainedCount===3,'incorrect retained Personal state');must(Array.isArray(value.htmlHashes)&&value.htmlHashes.length===3,'local HTML hashes required');for(const h of value.htmlHashes)hash(h,'Personal HTML hash');}
 return value;
}

// Comparison v2 preserves per-target rendered ranges in the raw receipt, while
// comparing source content selected from the same top-of-query position. DOM
// card counts and virtual-list overscan are deliberately not equality claims.
export function comparableContinuationSemantic(value){
 const result=structuredClone(value);
 if(result?.workload==='work-library')delete result.visibleIds;
 return canonicalContinuationValue(result);
}
