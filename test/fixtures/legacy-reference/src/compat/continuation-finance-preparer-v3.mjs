// Finite disposable source preparation. No ordinary startup or protection fallback.
import path from 'node:path';
import {randomUUID} from 'node:crypto';
import {performance} from 'node:perf_hooks';
import {createFinanceStore} from '../finance/store.mjs';
import {createFinanceService} from '../finance/service.mjs';
import {createFinanceServiceAdapter} from './finance-service-adapter.mjs';
import {createPreparationV3Recipe,preparationV3Hash} from './continuation-preparation-v3.mjs';
import {preparedElectronSession,enterPreparationV3Phase,getPreparationV3Context,claimPreparationV3Source,validatePreparationV3Context,takePreparationV3FinanceInputs,consumePreparationV3FinanceInputs,assertPreparationV3FinanceStoreAbsent,writePreparationV3Observation,closePreparationV3Phase,failPreparationV3Phase} from './continuation-preparation-io-v3.mjs';

const must=(v,m)=>{if(!v)throw Error('v3 Finance preparation '+m);};
const same=(a,b)=>preparationV3Hash(a)===preparationV3Hash(b);
const blocked=()=>{throw Error('Providers and external navigation forbidden during Finance preparation');};
const rowFields=['id','itemId','accountId','date','merchant','amountMinor','currency','category','flow','pending'];
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&Object.keys(v).every(k=>keys.includes(k));
const sortRows=rows=>[...rows].sort((a,b)=>a.id.localeCompare(b.id));
const scope={month:'2026-11',currency:'USD'};

export function selectElectronPreparationV3Route({nonce,v3PlanPresent,legacyPlanPresent}={}){
 must(typeof v3PlanPresent==='boolean'&&typeof legacyPlanPresent==='boolean','exact route plan presence required');
 if(nonce===undefined&&!v3PlanPresent)return'legacy';
 must(typeof nonce==='string'&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(nonce)&&v3PlanPresent&&!legacyPlanPresent,'mixed/invalid schema3 route, nonce or plan');return'v3';
}

export async function writeElectronPreparationReceiptV3(result,stream=process.stdout){
 const text=JSON.stringify(result)+'\n';must(Buffer.byteLength(text)<128*1024,'preparation wire receipt bound exceeded');
 await new Promise((resolve,reject)=>stream.write(text,error=>error?reject(error):resolve()));
}

// Delegate the existing async Electron facade; this is not a crypto writer or
// independent Windows/DPAPI proof. Actual process acceptance belongs to parent.
export function createElectronFinanceProtectionV3(safeStorage){
 let availableObserved=null,backend='unreported';
 return{
  async available(){
   const available=await safeStorage.isAsyncEncryptionAvailable();const selected=safeStorage.getSelectedStorageBackend?.();backend=typeof selected==='string'?selected:'unreported';
   availableObserved=available===true&&!['basic_text','plaintext'].includes(backend);return availableObserved;
  },
  encrypt:text=>safeStorage.encryptStringAsync(text),
  async decrypt(bytes){const value=await safeStorage.decryptStringAsync(bytes);must(typeof value?.result==='string','protected Finance decrypt result unavailable');return value.result;},
  observation:()=>({kind:'electron-async-safeStorage-api',available:availableObserved,backend,independentOsProtectionProof:false}),
 };
}

function healthy(finance,count,revision){
 const s=finance.snapshot();must(s&&s.protectedStorage===true&&s.configured===false&&s.environment===null&&s.link===null&&s.busy===false&&!s.error&&s.revision===revision&&s.transactions.length===count,'source state/count/revision unavailable');
 must(same(s.budgets,{}),'preparation budget differs from empty recipe');return s;
}
function checkRows(snapshot,recipe){
 must(snapshot.transactions.length===25000&&snapshot.transactions.every(r=>exact(r,rowFields)),'source row fields/count differ');
 const rows=sortRows(snapshot.transactions);must(new Set(rows.map(r=>r.id)).size===25000&&preparationV3Hash(rows)===recipe.finance.rowsSha256,'reopened source row corpus/hash differs');
 must(snapshot.accounts.length===1&&snapshot.items.length===1,'source account/item count differs');const account=snapshot.accounts[0],item=snapshot.items[0];
 must(account.id===recipe.finance.accountId&&account.itemId===recipe.finance.itemId&&account.type==='imported'&&account.currency==='USD'&&account.name===recipe.finance.importOptions.accountName&&account.balanceMinor===null&&account.balanceAt===null&&item.id===recipe.finance.itemId&&item.source==='csv'&&item.status==='imported','source imported account/item differs');return rows;
}

async function observeSource(finance,recipe,check){
 const snapshot=healthy(finance,25000,3),rows=checkRows(snapshot,recipe),summary=finance.summary({month:recipe.finance.month,currency:recipe.finance.currency,today:recipe.finance.today});
 must(same(summary,recipe.finance.summary),'fresh source fixed-date summary differs');
 const generation=randomUUID(),adapter=createFinanceServiceAdapter({finance,generation});let sequence=0,pages=0;
 const call=async(method,params)=>{check();const result=await adapter.request({kind:'native',generation,ownerId:'preparation-v3-finance-reader',requestId:String(++sequence)},method,params);check();must(Buffer.byteLength(JSON.stringify(result))<=128*1024,'source response exceeds inline bound');return result;};
 try{
  const aggregate=await call('finance.summary.read',scope),{omitted,...projected}=aggregate.summary;
  must(same(omitted,{categories:0,recurring:0,possibleDuplicates:0})&&same(projected,summary)&&same(aggregate.budgets,{})&&aggregate.revision===3&&aggregate.sample===false,'source adapter summary/budget/omissions differ');
  async function readPages(query){const found=[];let cursor;const seen=new Set();do{
   const page=await call('finance.transactions.read',{...scope,revision:3,pageSize:100,...(query!==undefined?{query}:{}),...(cursor?{cursor}:{})});
   must(page.revision===3&&page.rows.length<=100&&Number.isSafeInteger(page.total)&&page.total<=25000,'source page revision/count differs');
   if(query===undefined)pages++;for(const row of page.rows){must(!seen.has(row.id),'source page repeated row');seen.add(row.id);found.push(row);}must(found.length<=25000&&(!page.nextCursor||page.rows.length>0),'source page stalled/exceeded count');cursor=page.nextCursor;
   if(!cursor)must(found.length===page.total,'source page total differs');
  }while(cursor);return found;}
  const paged=await readPages();must(same(sortRows(paged),rows),'source paged row corpus differs');const queries=[];
  for(const q of recipe.finance.queries){const found=await readPages(q.query),expected=rows.filter(r=>`${r.merchant} ${r.category}`.toLowerCase().includes(q.query.toLowerCase()));must(same(sortRows(found),expected)&&found.some(r=>r.id===q.id),'source query target/rows differ');queries.push({cycle:q.cycle,query:q.query,targetId:q.id,observedIds:found.map(r=>r.id)});}
  const end=healthy(finance,25000,3);must(same(sortRows(end.transactions),rows),'source rows changed during bounded readback');
  return{rows,summary,budgets:snapshot.budgets,revision:3,accounts:snapshot.accounts,items:snapshot.items,pages,queries,adapterSummary:aggregate.summary};
 }finally{await adapter.close();}
}

export async function prepareFinanceV3({admission,inputCapability,protectionFactory,storeFactory=createFinanceStore,serviceFactory=createFinanceService}={}){
 // Duplicate denial stays outside the real owner's failure handler.
 const context=claimPreparationV3Source(admission,'finance'),recipe=createPreparationV3Recipe(),deadline=performance.now()+55000;
 const check=()=>{getPreparationV3Context(admission,'finance');must(performance.now()<deadline,'55s preparation budget expired; outcome unknown');};
 const services=new Map(),imports=[];let failure,observed,protection;
 async function close(name){const service=services.get(name);if(service){services.delete(name);await service.close();}}
 try{
  check();await validatePreparationV3Context(admission,'finance');check();
  const cap=inputCapability??await takePreparationV3FinanceInputs(admission);check();const batches=consumePreparationV3FinanceInputs(admission,cap);
  await assertPreparationV3FinanceStoreAbsent(admission);check();must(typeof protectionFactory==='function','deferred protection factory required');
  protection=await protectionFactory();check();must(protection&&typeof storeFactory==='function'&&typeof serviceFactory==='function','source protection/store/service factories required');
  const dir=context.binding.target==='native'?path.join(context.dataDir,'finance'):path.join(context.dataDir,'work','finance'),store=await storeFactory({dir,protection});check();must(store.available===true,'protected Finance storage unavailable');
  let writer=serviceFactory({store,clientFactory:blocked,openExternal:blocked});services.set('writer',writer);healthy(writer,0,0);
  let total=0;
  for(let i=0;i<3;i++){
   check();const preview=writer.previewCsv(batches[i].csv,recipe.finance.importOptions,`finance-${i+1}.csv`),count=recipe.finance.batches[i].count;
   must(preview.rows===count&&preview.added===count&&preview.duplicates===0,'source import preview batch differs');check();
   await writer.command({type:'importCommit',id:preview.id});check();total+=count;healthy(writer,total,i+1);
   imports.push({id:batches[i].id,previewId:preview.id,rows:preview.rows,added:preview.added,duplicates:preview.duplicates,total,revision:i+1});
  }
  const closedWriter=writer;await close('writer');writer=null;check();
  const reopened=await storeFactory({dir,protection});check();must(reopened!==store&&reopened.available===true,'fresh protected store unavailable or reused');
  const reader=serviceFactory({store:reopened,clientFactory:blocked,openExternal:blocked});must(reader!==closedWriter,'fresh source service required; closed service reused');services.set('reader',reader);
  observed=await observeSource(reader,recipe,check);check();await close('reader');check();
 }catch(e){failure=e;}
 for(const name of [...services.keys()])try{await close(name);}catch(e){failure=failure?new AggregateError([failure,e],failure.message+'; source close failed: '+e.message):e;}
 if(failure){await failPreparationV3Phase(admission,failure);throw failure;}
 try{
  check();const receipt=await writePreparationV3Observation(admission,{...observed,imports,factoryOrigin:storeFactory===createFinanceStore&&serviceFactory===createFinanceService?'existing-source':'injected',protectionApi:protection.observation?.()??{kind:'injected-seam',independentOsProtectionProof:false},sourceAuthenticated:false,protectedStoreVerified:false,runtimeAcceptance:false});
  check();await closePreparationV3Phase(admission,receipt);must(performance.now()<deadline,'55s preparation budget expired after local close; outcome unknown');
  return{status:'local-owner-closed-awaiting-parent',receipt,runtimeAuthority:false};
 }catch(e){await failPreparationV3Phase(admission,e);throw e;}
}

export async function prepareElectronFinanceV3({fixtureRoot,dataDir,nonce,app,safeStorage,onProfileSelected,enabled=process.env.MUSEBENCH_RUST_FIXTURE_ALLOW}={}){
 must(enabled==='synthetic-only','explicit synthetic-only Electron preparation required');let admission;
 try{
  admission=await enterPreparationV3Phase({fixtureRoot,dataDir,target:'electron',phase:'finance',nonce});
  return await prepareFinanceV3({admission,protectionFactory:async()=>{
   const context=getPreparationV3Context(admission,'finance');
   // Chromium flushes its shader caches at process exit, after the source
   // owner closes. Keep that browser session outside the sealed store while
   // retaining the original userData identity for real safeStorage.
   const session=await preparedElectronSession(context.fixtureRoot,context.binding,'prepare');
   app.setPath('userData',context.dataDir);
   app.setPath('sessionData',session);
   app.commandLine.appendSwitch('disable-gpu-shader-disk-cache');
   onProfileSelected?.();
   console.error('finance-preparation-v3: stage=await-app-ready');
   await app.whenReady();
   console.error('finance-preparation-v3: stage=app-ready');
   return createElectronFinanceProtectionV3(safeStorage);
  }});
 }catch(e){if(admission)await failPreparationV3Phase(admission,e);throw e;}
}
