// Explicit headless fixture preparation only. Never call from normal startup,
// a page, an already-open Finance owner, or the native CSV chooser UI.
import {readFile,writeFile,lstat,open,unlink} from 'node:fs/promises';
import path from 'node:path';
import {randomUUID} from 'node:crypto';
import {createFinanceStore} from '../finance/store.mjs';
import {createFinanceService} from '../finance/service.mjs';
import {createFinanceProtection} from './finance-protection.mjs';
import {validateFixtureProfile,createRustHost} from './rust-host.mjs';
import {createNativeFileTransfer} from './native-file-transfer.mjs';
import {validateFinanceEnvelope,validateFinanceNativeEnvelope} from './finance-host-endpoint.mjs';
import {validateEditorEnvelope} from './editor-host-endpoint.mjs';
import {fixturePath} from '../../electron/rust-migration-fixture.mjs';
import {continuationHash,prepareContinuationFinance,observeFinance,canonicalContinuationValue} from './continuation-workload-fixture.mjs';

const must=(value,message,code='rejected')=>{if(!value){const error=Error(message);error.code=code;throw error;}};
// Dedicated pre-GPUI bootstrap. No normal controller, Work database, provider,
// Personal listener or native HTTP adapter is constructed on this route.
export async function openNativeFinancePreparationHost({fixtureRoot,dataDir,generation,ownerCapability,mode='native-headless-v1',input=process.stdin,output=process.stdout,onDisconnect=()=>{process.exitCode=1;}}){
  must(['native-headless-v1','native-headless-v3'].includes(mode),'Fixed native preparation mode required.');
  ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
  const parentPath=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,'.rust-profile-owner.json')));
  const parent=JSON.parse(await readFile(parentPath,'utf8'));
  must(typeof ownerCapability==='string'&&ownerCapability.length>0&&parent.schemaVersion===1&&parent.capability===ownerCapability&&parent.generation===generation&&parent.dataDir===dataDir&&Number.isSafeInteger(parent.pid)&&parent.pid>0,'Inherited preparation profile owner required.');
  process.kill(parent.pid,0);
  await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,'.musebench-pilot-owner.lock')));
  const ownerPath=path.join(dataDir,'.rust-host-owner.json'),owner={schemaVersion:1,generation,dataDir,pid:process.pid,capability:randomUUID()};
  const file=await open(ownerPath,'wx');try{await file.writeFile(JSON.stringify(owner));await file.sync();}finally{await file.close();}
  let transfer,host,release;
  try{
    transfer=await createNativeFileTransfer({profileDir:dataDir,generation});
    const planPath=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,mode==='native-headless-v3'?'continuation-preparation-v3-plan.json':'continuation-prepare-plan.json')));
    const bytes=await readFile(planPath);must(bytes.length<=8192,'Bounded preparation plan required.');const plan=JSON.parse(bytes);
    let attempted=false,closed=false;
    const codeAdapter={subscribe:()=>()=>{},async request(request){must(request.method==='hello','Preparation has no Code operations.');return{protocol:2,generation,kind:'response',requestId:request.requestId,method:request.method,result:{protocol:2,generation,methods:['hello','shutdown'],capabilities:{fixture:true,realProviders:false,methods:['hello','shutdown'],availability:{}}}};},async closeSource(){closed=true;return{persistenceDrained:true,termination:'owner-must-confirm'};},releaseOwner(){return release??=(async()=>{const held=await fixturePath(fixtureRoot,path.relative(fixtureRoot,ownerPath));const current=JSON.parse(await readFile(held,'utf8'));must(current.capability===owner.capability&&current.generation===generation,'Preparation owner changed.');await unlink(held);})();}};
    // The native actor always asks for an editor shutdown fence. This isolated
    // composition constructed zero editors; expose only that lifecycle proof,
    // without creating an editor controller or accepting an editor registration.
    const editorAdapter={shutdownState:()=>({blocked:false}),async request(request){validateEditorEnvelope(request,generation);must(request.method==='shutdownState','Preparation has no editor operations.');return{blocked:false};},async close(){}};
    const planSha256=continuationHash(bytes);let preparationOwner,revoked=false;
    const financeFactory=async keys=>({
      subscribe:()=>()=>{},fileRevision:()=>revoked?undefined:0,
      async request(request){validateFinanceEnvelope(request,generation);must(false,'Ordinary Finance operations are unavailable in preparation.','unavailable');},
      async native(request){
        validateFinanceNativeEnvelope(request,generation);must(!closed&&!revoked,'Preparation closed.');
        const ownerId='native-finance-'+request.requestId.split('-')[1];
        if(request.method==='preparationBind'){
          must(!preparationOwner&&!attempted&&request.params.planSha256===planSha256,'Exact single preparation plan binding required.');
          preparationOwner=ownerId;return{revision:0,preparation:true,planSha256};
        }
        must(preparationOwner===ownerId,'Preparation belongs to another native owner.','denied');
        if(request.method==='revokeOwner'){revoked=true;return{revoked:true};}
        if(mode==='native-headless-v3'){
          must(request.method==='prepareFixtureV3'&&!attempted&&request.params.planSha256===planSha256,'One exact V3 preparation request required.');
          attempted=true;
          const {enterPreparationV3Phase}=await import('./continuation-preparation-io-v3.mjs');
          const {prepareFinanceV3}=await import('./continuation-finance-preparer-v3.mjs');
          const admission=await enterPreparationV3Phase({fixtureRoot,dataDir,target:'native',phase:'finance',nonce:request.params.nonce,nativeHost:{generation,profileCapability:ownerCapability,hostCapability:owner.capability}});
          return prepareFinanceV3({admission,protectionFactory:async()=>{
            const actual=createFinanceProtection(keys),observed={available:false,encryptions:0,decryptions:0};
            return {async available(){const value=await actual.available();observed.available=value===true;return value;},
              async encrypt(value){const result=await actual.encrypt(value);observed.encryptions++;return result;},
              async decrypt(value){const result=await actual.decrypt(value);observed.decryptions++;return result;},
              observation:()=>({kind:'native-dpapi-key-transport-api',...observed,independentOsProtectionProof:false})};
          }});
        }
        must(request.method==='prepareFixture'&&!attempted&&request.params.planSha256===planSha256,'One explicit held CSV preparation request required.');
        attempted=true;
        const context={kind:'native',generation,ownerId,requestId:request.requestId};
        return prepareNativeFinance({enabled:'native-headless-v1',fixtureRoot,dataDir,generation,sourceSha256:plan.sourceSha256,keys,imports:transfer.financeImports,context,grant:request.params.grant});
      },
      async close(){closed=true;}
    });
    host=createRustHost({codeAdapter,editorAdapter,nativeSemantics:true,nativeFiles:transfer,generation,input,output,onDisconnect,financeFactory});
    return host;
  }catch(error){await transfer?.close();throw error;}
}
export async function prepareNativeFinance({enabled,fixtureRoot,dataDir,generation,sourceSha256,keys,imports,context,grant}){
  must(enabled==='native-headless-v1','Explicit native headless preparation flag required.');
  ({fixtureRoot,dataDir}=await validateFixtureProfile({fixtureRoot,dataDir}));
  must(context?.kind==='native'&&context.generation===generation&&/^native-finance-[1-9][0-9]*$/.test(context.ownerId),'Private Finance preparation owner required.');
  const planPath=await fixturePath(fixtureRoot,path.relative(fixtureRoot,path.join(dataDir,'continuation-prepare-plan.json')));
  const planBytes=await readFile(planPath);must(planBytes.length<=8192,'Bounded native preparation plan required.');
  const plan=JSON.parse(planBytes),fields=['schemaVersion','scope','target','providers','workload','profile','csvSha256','sourceSha256'];
  must(Object.keys(plan).length===fields.length&&Object.keys(plan).every(k=>fields.includes(k))&&plan.schemaVersion===1&&plan.scope==='current-continuation-preparation'&&plan.target==='native'&&plan.providers===false&&plan.workload==='finance'&&plan.profile===dataDir,'Invalid native protected preparation plan.');
  must(/^[a-f0-9]{64}$/.test(sourceSha256??'')&&plan.sourceSha256===sourceSha256&&/^[a-f0-9]{64}$/.test(plan.csvSha256??''),'Native preparation source identity mismatch.');
  const storeDir=path.join(dataDir,'finance'),storeFile=path.join(storeDir,'finance.bin');
  let exists=true;try{await lstat(storeFile);}catch(error){if(error.code==='ENOENT')exists=false;else throw error;}
  must(!exists,'Refusing to replace an existing Finance store during preparation.');
  const selected=await imports.read(context,grant);
  must(selected?.name==='finance.csv'&&typeof selected.text==='string'&&continuationHash(Buffer.from(selected.text,'utf8'))===plan.csvSha256,'Held fixture Finance CSV identity mismatch.');
  const protection=createFinanceProtection(keys),blocked=()=>{throw Error('Providers forbidden during native Finance preparation.');};
  let finance;
  try{
    const store=await createFinanceStore({dir:storeDir,protection});must(store.available===true,'Native protected Finance storage unavailable.','unavailable');
    finance=createFinanceService({store,clientFactory:blocked,openExternal:blocked});
    const observed=await prepareContinuationFinance({finance,csv:selected.text});
    await finance.close();finance=null;
    // Reopen through the same actual inherited native key lane, never a clear
    // text fallback or the pre-commit in-memory source snapshot.
    const reopened=await createFinanceStore({dir:storeDir,protection});must(reopened.available===true,'Native protected Finance readback unavailable.','unavailable');
    finance=createFinanceService({store:reopened,clientFactory:blocked,openExternal:blocked});
    const durable=observeFinance(finance);
    must(JSON.stringify(canonicalContinuationValue(durable))===JSON.stringify(canonicalContinuationValue(observed)),'Native protected Finance durable readback changed.');
    await finance.close();finance=null;
    const receipt={schemaVersion:1,planSha256:continuationHash(planBytes),target:'native',owner:{name:'finance-preparer',status:'closed'},observed:durable};
    await writeFile(path.join(dataDir,'continuation-prepare-result.json'),JSON.stringify(receipt)+'\n',{flag:'wx'});
    return receipt;
  }finally{await finance?.close();}
}
