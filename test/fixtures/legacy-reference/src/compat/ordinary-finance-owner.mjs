// Private ordinary-profile Finance owner. No account/provider or arbitrary file API.
import path from 'node:path';
import {lstat,realpath} from 'node:fs/promises';
import {randomUUID} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import {createFinanceStore} from '../finance/store.mjs';
import {createFinanceService} from '../finance/service.mjs';
import {financeQuestion,formatMoney,currencyDigits,financeDate} from '../shared/finance-model.mjs';
import {formatOrdinaryMoney,validOrdinaryFinanceColumns} from './ordinary-finance-csv.mjs';
import {createFinanceProtection} from './finance-protection.mjs';
import {nativeFinanceOrder} from './ordinary-finance-state.mjs';
import {restoreNativeImportReview} from './ordinary-finance-import-handoff.mjs';
import {captureOrdinaryImport,publishOrdinaryImport} from './ordinary-finance-import.mjs';
import {createOrdinaryFinanceFileUpload} from './ordinary-finance-file-upload.mjs';
const error=(code)=>Object.assign(Error('Ordinary Finance is unavailable or changed.'),{code});
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const same=(a,b)=>process.platform==='win32'?a.toLowerCase()===b.toLowerCase():a===b;
const blocked=()=>{throw error('unavailable');};
// Imported dates and fixed-width lowercase hash IDs have binary order under
// ordinary English collation. Preserve the user's exact Intl order for other
// locales and historical IDs, sending a bounded permutation once per request.
function transactionOrder(rows){
 if(nativeFinanceOrder()&&rows.every(r=>/^\d{4}-\d{2}-\d{2}$/.test(r?.date)&&/^csv-[0-9a-f]{64}$/.test(r?.id)))return null;
 if(rows.some(r=>typeof r?.date!=='string'||typeof r?.id!=='string'))return null;
 const slots=Array.from(rows.keys()).sort((i,j)=>rows[j].date.localeCompare(rows[i].date)||rows[i].id.localeCompare(rows[j].id));
 const bytes=Buffer.allocUnsafe(slots.length*2);
 slots.forEach((slot,i)=>bytes.writeUInt16LE(slot,i*2));
 return bytes.toString('base64');
}
function transactionDisplay({id,accountId,date,merchant,amountMinor,currency,category,flow,pending}){
 return {id,accountId,date,merchant,amountMinor,currency,category,flow,pending,formattedAmount:formatOrdinaryMoney(amountMinor,currency)};
}
function cleanRecord(value){
 if(value===null)return;
 if(value?.version!==1||value.config!==null||value.link!==null||!Array.isArray(value.items)||!Array.isArray(value.accounts)||!Array.isArray(value.transactions)||value.items.some(x=>x.source!=='csv')||value.accounts.some(x=>x.type!=='imported')||value.items.length>16||value.accounts.length>100||value.transactions.length>25000)throw error('unavailable');
}
function sourceRows(state){
 const identity=value=>typeof value==='string'&&value.length>0&&value.length<=250&&!/[\x00-\x1f\x7f]/.test(value);
 const ids=new Set(state.items.map(item=>item.id)),accounts=new Map(state.accounts.map(account=>[account.id,account.itemId]));
 if(!Number.isSafeInteger(state.revision)||state.revision<0||ids.size!==state.items.length||accounts.size!==state.accounts.length||state.items.some(item=>item.source!=='csv'||!identity(item.id)||typeof item.institution!=='string'||item.institution.length>180||/[\x00-\x1f\x7f]/.test(item.institution))||state.accounts.some(account=>!ids.has(account.itemId)||!identity(account.id))||state.transactions.some(row=>!ids.has(row.itemId)||accounts.get(row.accountId)!==row.itemId))throw error('unavailable');
 return state.items.map(({id,institution})=>{
  const linked=state.accounts.filter(row=>row.itemId===id);
  const currencies=[...new Set(linked.map(account=>account.currency))].sort();
  if(currencies.some(value=>typeof value!=='string'||!/^[A-Z]{3}$/.test(value)))throw error('unavailable');
  return {id,institution,currencies,accountCount:linked.length,transactionCount:state.transactions.filter(row=>row.itemId===id).length};
 });
}
// Destructive whole-store review admits only the exact original CSV schema.
// Existing reads/source removal retain their current compatibility behavior.
function clearCounts(record,state){
 const text=(v,max)=>typeof v==='string'&&v.length<=max&&!/[\x00-\x1f\x7f]/.test(v),identity=v=>text(v,250)&&v.length>0;
 const currency=v=>{try{return typeof v==='string'&&/^[A-Z]{3}$/.test(v)&&Number.isInteger(currencyDigits(v));}catch{return false;}};
 sourceRows(state);
 if(state.busy||state.error||!exact(state.budgets,Object.keys(state.budgets??{}))||Object.keys(state.budgets).length>100)throw error('unavailable');
 if(record!==null){
  if(!exact(record,['version','revision','clientUserId','config','items','accounts','transactions','budgets','link'])||!identity(record.clientUserId)||record.revision!==state.revision||record.config!==null||record.link!==null)throw error('unavailable');
  if(record.items.some(r=>!exact(r,['id','source','institution','status','lastSync','error'])||r.source!=='csv'||r.status!=='imported'||r.error!==null||!text(r.institution,180)||typeof r.lastSync!=='string'||!Number.isFinite(Date.parse(r.lastSync))))throw error('unavailable');
  const accounts=new Map(record.accounts.map(a=>[a.id,a])),transactions=new Set();
  if(record.accounts.some(a=>!exact(a,['id','itemId','name','mask','type','currency','balanceMinor','balanceAt'])||a.type!=='imported'||!text(a.name,180)||a.mask!==''||a.balanceMinor!==null||a.balanceAt!==null||!currency(a.currency)))throw error('unavailable');
  for(const r of record.transactions){let date=false;try{date=financeDate(r.date)===r.date;}catch{}if(!exact(r,['date','merchant','amountMinor','category','flow','pending','id','itemId','accountId','currency'])||!identity(r.id)||transactions.has(r.id)||!date||!text(r.merchant,400)||!text(r.category,80)||!Number.isSafeInteger(r.amountMinor)||!currency(r.currency)||accounts.get(r.accountId)?.currency!==r.currency||!['expense','income','refund','transfer'].includes(r.flow)||typeof r.pending!=='boolean')throw error('unavailable');transactions.add(r.id);}
 }
 for(const [key,value]of Object.entries(state.budgets)){if(!currency(key.slice(0,3))||key[3]!==':'||!text(key.slice(4),80)||!key.slice(4).trim()||key.slice(4)!==key.slice(4).trim()||!Number.isSafeInteger(value)||value<0||value>1e12)throw error('unavailable');}
 return {sourceCount:state.items.length,accountCount:state.accounts.length,transactionCount:state.transactions.length,budgetCount:Object.keys(state.budgets).length};
}
export async function openOrdinaryFinance({dataDir,generation,keys,assertCurrent,publishFile}){
 if(!path.isAbsolute(dataDir??'')||typeof generation!=='string'||typeof assertCurrent!=='function'||typeof keys?.request!=='function'||typeof publishFile!=='function')throw error('unavailable');
 const dir=path.join(dataDir,'finance');await assertCurrent();const st=await lstat(dir);if(!st.isDirectory()||st.isSymbolicLink()||!same(path.resolve(dir),path.resolve(await realpath(dir))))throw error('unavailable');
 const protection=createFinanceProtection(keys),openStore=()=>createFinanceStore({dir,protection,publishFile});
 let store=await openStore();await assertCurrent();if(!store.available)throw error('unavailable');
 const service=store=>createFinanceService({store,clientFactory:blocked,openExternal:blocked});
 let record=store.read();cleanRecord(record);let finance=service(store);const fileUpload=createOrdinaryFinanceFileUpload();let closed=false,closing=false,uncertain=false,busy=false,active=null,preview=null,sourceReview=null,clearReview=null;const cursors=new Map();
 let previewTimer;
 const orders=new WeakMap();
 const discardPreview=()=>{clearTimeout(previewTimer);preview?.capture?.bytes.fill(0);preview=null;};
 const current=async()=>{if(closing||closed||uncertain)throw error('unavailable');await assertCurrent();if(closing||closed||uncertain)throw error('unavailable');};
 const readDisk=async()=>{await current();const fresh=await createFinanceStore({dir,protection});if(!fresh.available)throw error('unavailable');const value=fresh.read();cleanRecord(value);await current();return {value,digest:fresh.ciphertextDigest()};};
 const disk=async()=>(await readDisk()).value;
 const verify=async()=>{const fresh=await readDisk();if(!isDeepStrictEqual(fresh.value,record))throw error('stale');return fresh.digest;};
 // Native calculations authenticate the file themselves. For the common case
 // a digest check avoids decrypting and cloning 25,000 rows in both runtimes.
 // Re-encrypting identical JSON is still an unchanged ledger for existing readers.
 const verifyCiphertext=async()=>{
  await current();if(!await protection.available())throw error('unavailable');
  const actual=await store.readCiphertextDigest();await current();
  return actual===store.ciphertextDigest()?actual:verify();
 };
 const snapshot=()=>{const state=finance.snapshot();if(!state.protectedStorage||state.configured||state.link||state.items.some(x=>x.source!=='csv')||state.accounts.some(x=>x.type!=='imported'))throw error('unavailable');return state;};
 async function request(params,readNativeSummary,composeNativeAnswer,saveNativeBudget,saveNativeRemoval,saveNativeImport,readNativePage,readNativePreview){
  if(!params||typeof params!=='object'||Array.isArray(params)||busy)throw error('rejected');busy=true;
  active=(async()=>{await current();
   if(params.operation==='csvChunk')return fileUpload.chunk(params);
   if(params.operation==='csvCancel')return fileUpload.cancel(params);
   if(!['csvBegin','csvPreview'].includes(params.operation))fileUpload.clear();
   const nativePage=readNativePage&&params.operation==='transactions';
   const nativeRead=nativePage||readNativePreview&&['preview','filePreview','csvPreview'].includes(params.operation)||readNativeSummary&&['overview','question','budgetReview'].includes(params.operation);
   const verifyRead=nativeRead||(saveNativeBudget&&params.operation==='budgetSet')?verifyCiphertext:verify;
   const expectedSha256=await verifyRead(),state=nativeRead?(record??{revision:0,budgets:{},transactions:[]}):snapshot();
   let nativeProjection=false;
   const readSummary=async()=>{
    const today=new Date().toISOString().slice(0,10),options={month:params.month,currency:params.currency,today};
    if(readNativeSummary){
     const summary=await readNativeSummary({today,digits:currencyDigits(params.currency),expectedSha256});
     if(summary!==null){
      nativeProjection=true;
      // JSON cannot carry -0. The model negates the signed income sum,
      // including an empty month, before currency display and question text.
      for(const row of [summary,...summary.months])if(row.income===0)row.income=-0;
      if(Object.is(summary.income,-0)&&summary.spending===0)summary.cashFlow=-0;
      return summary;
     }
    }
    return finance.summary(options);
   };
   async function previewCsv(text,options,name){
    let capture;
    try{
     if(readNativePreview){
      if(!saveNativeImport)throw error('rejected');
      const {proof,confirmation,sample,negativeZero}=await readNativePreview({expectedSha256,revision:state.revision,digits:currencyDigits(options.currency)});
      if(proof.revision!==state.revision||!isDeepStrictEqual(proof.columns,options.columns??null)||confirmation.label!==options.accountName||confirmation.currency!==options.currency)throw error('unavailable');
      await verifyCiphertext();
      capture={bytes:Buffer.alloc(0),expires:Date.now()+600000,native:confirmation};
      preview={id:proof.id,revision:proof.revision,added:proof.added,duplicates:proof.duplicates,columns:options.columns===undefined?undefined:structuredClone(options.columns),capture};
      previewTimer=setTimeout(discardPreview,600001);previewTimer.unref?.();
      return {revision:proof.revision,preview:{id:proof.id,name:name.trim().slice(0,180).toWellFormed(),rows:proof.rows,added:proof.added,duplicates:proof.duplicates,sample:sample.map((row,i)=>({...row,formattedAmount:formatOrdinaryMoney(negativeZero.includes(i)?-0:row.amountMinor,row.currency)}))},nativeImport:proof};
     }
     const value=finance.previewCsv(text,options,name,saveNativeImport?(parsed,expires)=>{capture=captureOrdinaryImport(parsed,expires);}:undefined);
     await verify();
     preview={id:value.id,revision:state.revision,added:value.added,duplicates:value.duplicates,columns:options.columns===undefined?undefined:structuredClone(options.columns),capture};
     const response={revision:state.revision,preview:{...value,sample:value.sample.map(row=>({...row,formattedAmount:formatOrdinaryMoney(row.amountMinor,row.currency)}))}};
     if(capture){
      // Native text is Unicode scalar text. Keep the original JS row bytes
      // in the capture when the parser cuts a surrogate pair at its limit.
      for(const sample of response.preview.sample){sample.merchant=sample.merchant.toWellFormed();sample.category=sample.category.toWellFormed();}
      response.nativeImport={id:value.id,revision:state.revision,columns:preview.columns??null,rows:value.rows,added:value.added,duplicates:value.duplicates,bytes:capture.bytes.length,sha256:capture.sha256};
      previewTimer=setTimeout(discardPreview,Math.max(1,capture.expires-Date.now()+1));previewTimer.unref?.();
     }
     return response;
    }catch(e){capture?.bytes.fill(0);throw e;}
   }
   if(params.operation==='csvBegin'||params.operation==='filePreview'){
    if(typeof params.currency!=='string'||params.currency.length!==3||!['expense','income'].includes(params.positive)||typeof params.accountName!=='string'||!params.accountName.trim()||params.accountName!==params.accountName.trim()||params.accountName.length>80||/[\x00-\x1f\x7f]/.test(params.accountName)||!validOrdinaryFinanceColumns(params.columns))throw error('rejected');
    discardPreview();
    if(params.operation==='filePreview'){
     if(!readNativePreview||params.revision!==state.revision||typeof params.name!=='string'||!params.name||Buffer.byteLength(params.name)>240||/[\x00-\x1f\x7f/\\:*?"<>|]/.test(params.name)||!params.name.toLowerCase().endsWith('.csv')||
        !Number.isSafeInteger(params.bytes)||params.bytes<1||params.bytes>2*1024*1024||!/^[a-f0-9]{64}$/.test(params.sha256??''))throw error('rejected');
     return previewCsv(null,params,params.name);
    }
    return fileUpload.begin(params,state.revision);
   }
   if(params.operation==='csvPreview'){
    discardPreview();const input=fileUpload.finish(params,state.revision);
    return previewCsv(input.text,input.options,input.name);
   }
   if(!['clearReview','clearCancel','clearLocal'].includes(params.operation))clearReview=null;
   if(params.operation==='clearReview'){
    clearReview=null;if(!exact(params,['operation','revision'])||!Number.isSafeInteger(params.revision)||params.revision<0||params.revision>=Number.MAX_SAFE_INTEGER)throw error('rejected');
    if(params.revision!==state.revision)throw error('stale');
    const counts=clearCounts(record,state);await verify();clearReview={reviewId:randomUUID(),selection:'all-local-csv-finance',revision:state.revision,...counts};return structuredClone(clearReview);
   }
   async function removeLocal(expectedRecord,expectedState){
    if(typeof saveNativeRemoval!=='function')throw error('unavailable');
    const digest=await verify();
    let receipt;
    try{receipt=await saveNativeRemoval({expectedSha256:digest});}
    catch(e){if(e?.code==='stale'||e?.code==='rejected')throw e;uncertain=true;throw error('unknown');}
    try{
     await current();const reopened=await openStore(),persisted=reopened.read();
     if(!reopened.available||!persisted||receipt.sha256!==reopened.ciphertextDigest()||receipt.revision!==state.revision+1||
        receipt.sourceCount!==expectedState.items.length||receipt.accountCount!==expectedState.accounts.length||receipt.transactionCount!==expectedState.transactions.length||
        !isDeepStrictEqual(expectedRecord(persisted),persisted))throw Error('Finance removal disk receipt mismatch.');
     const next=service(reopened);
     if(!isDeepStrictEqual(next.snapshot(),expectedState)){await next.close();throw Error('Finance removal state mismatch.');}
     await finance.close();finance=next;store=reopened;record=persisted;await current();
     return receipt;
    }catch{uncertain=true;throw error('unknown');}
   }
   if(params.operation==='clearCancel'||params.operation==='clearLocal'){
    const reviewed=clearReview;clearReview=null;const cancel=params.operation==='clearCancel',fields=['operation','reviewId','revision',...(cancel?[]:['selection','sourceCount','accountCount','transactionCount','budgetCount'])];
    if(!exact(params,fields)||typeof params.reviewId!=='string'||!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(params.reviewId)||!Number.isSafeInteger(params.revision))throw error('rejected');
    if(!reviewed||reviewed.reviewId!==params.reviewId||reviewed.revision!==params.revision||state.revision!==params.revision)throw error('stale');
    if(cancel)return {reviewId:reviewed.reviewId,revision:state.revision,cancelled:true};
    const counts=clearCounts(record,state);
    if(params.selection!==reviewed.selection||!isDeepStrictEqual(counts,Object.fromEntries(Object.keys(counts).map(k=>[k,params[k]])))||!isDeepStrictEqual(counts,Object.fromEntries(Object.keys(counts).map(k=>[k,reviewed[k]]))))throw error('stale');
    discardPreview();sourceReview=null;cursors.clear();
    const expectedState={...state,revision:state.revision+1,items:[],accounts:[],transactions:[],budgets:{}};
    const receipt=await removeLocal(persisted=>{
     if(typeof persisted.clientUserId!=='string'||!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(persisted.clientUserId)||persisted.clientUserId===record?.clientUserId)throw Error('Invalid new ledger identity.');
     return {version:1,revision:state.revision+1,clientUserId:persisted.clientUserId,config:null,items:[],accounts:[],transactions:[],budgets:{},link:null};
    },expectedState);
    return {reviewId:reviewed.reviewId,selection:reviewed.selection,revision:receipt.revision,cleared:counts,sourceCount:0,accountCount:0,transactionCount:0,budgetCount:0};
   }
   if(exact(params,['operation'])&&params.operation==='state')return {revision:state.revision,accounts:state.accounts.map(({id,name,currency})=>({id,name,currency})),transactionCount:state.transactions.length};
   if(params.operation==='sources'){
    if(!exact(params,['operation']))throw error('rejected');
    const sources=sourceRows(state);await verify();sourceReview={revision:state.revision,sources:structuredClone(sources)};return {revision:state.revision,sources};
   }
   if(params.operation==='removeSource'){
    if(!exact(params,['operation','revision','itemId','accountCount','transactionCount'])||!Number.isSafeInteger(params.revision)||params.revision<0||params.revision>=Number.MAX_SAFE_INTEGER||typeof params.itemId!=='string'||!params.itemId||params.itemId.length>250||/[\x00-\x1f\x7f]/.test(params.itemId)||!Number.isSafeInteger(params.accountCount)||params.accountCount<0||params.accountCount>100||!Number.isSafeInteger(params.transactionCount)||params.transactionCount<0||params.transactionCount>25000)throw error('rejected');
    const selected=sourceRows(state).find(row=>row.id===params.itemId),reviewed=sourceReview?.sources.find(row=>row.id===params.itemId);
    if(!record||!selected||!reviewed||params.revision!==state.revision||sourceReview.revision!==state.revision||!isDeepStrictEqual(selected,reviewed)||selected.accountCount!==params.accountCount||selected.transactionCount!==params.transactionCount)throw error('stale');
    sourceReview=null;discardPreview();cursors.clear();
    const filtered=before=>({...before,revision:state.revision+1,items:before.items.filter(row=>row.id!==selected.id),accounts:before.accounts.filter(row=>row.itemId!==selected.id),transactions:before.transactions.filter(row=>row.itemId!==selected.id)});
    const expected=filtered(record),receipt=await removeLocal(()=>expected,filtered(state));
    return {revision:receipt.revision,removed:selected,sourceCount:receipt.sourceCount,accountCount:receipt.accountCount,transactionCount:receipt.transactionCount};
   }
   if(params.operation==='budgetReview'||params.operation==='budgetSet'){
    const update=params.operation==='budgetSet',fields=['operation','revision','month','currency','category',...(update?['amount','expectedMinor']:[])];
    if(!exact(params,fields)||!Number.isSafeInteger(params.revision)||typeof params.month!=='string'||!/^\d{4}-(0[1-9]|1[0-2])$/.test(params.month)||typeof params.currency!=='string'||!/^[A-Z]{3}$/.test(params.currency)||typeof params.category!=='string'||!params.category.trim()||params.category!==params.category.trim()||params.category.length>80||/[\x00-\x1f\x7f]/.test(params.category))throw error('rejected');
    if(params.revision!==state.revision)throw error('stale');
    let digits;try{digits=currencyDigits(params.currency);}catch{throw error('rejected');}
    const key=params.currency+':'+params.category,previous=Object.hasOwn(state.budgets,key)?state.budgets[key]:null;
    if(!update){const summary=await readSummary(),spent=summary.categories.find(row=>row.category===params.category)?.amountMinor??0;await verifyRead();return {revision:state.revision,month:params.month,currency:params.currency,category:params.category,digits,budgetMinor:previous,spentMinor:spent,formattedBudget:previous===null?null:formatOrdinaryMoney(previous,params.currency),formattedSpent:formatOrdinaryMoney(spent,params.currency)};}
    if(typeof params.amount!=='string'||params.amount.length>80||!(params.expectedMinor===null||Number.isSafeInteger(params.expectedMinor))||params.expectedMinor!==previous)throw error('stale');
    if(typeof saveNativeBudget!=='function')throw error('unavailable');
    let receipt;
    try{receipt=await saveNativeBudget({expectedSha256,digits});}
    catch(e){if(e?.code==='stale'||e?.code==='rejected')throw e;uncertain=true;throw error('unknown');}
    try{
     await current();
     const reopened=await openStore(),persisted=reopened.read(),amountMinor=receipt.amountMinor;
     cleanRecord(persisted);
     if(!reopened.available||reopened.ciphertextDigest()!==receipt.sha256||!persisted||receipt.revision!==state.revision+1||
        persisted.revision!==receipt.revision||persisted.budgets?.[key]!==amountMinor)throw Error('Budget disk receipt mismatch.');
     if(record){
      const full={...record,revision:receipt.revision,budgets:{...record.budgets,[key]:amountMinor}};
      if(!isDeepStrictEqual(persisted,full))throw Error('Finance data changed.');
     }else if(typeof persisted.clientUserId!=='string'||!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(persisted.clientUserId))throw Error('Invalid new ledger identity.');
     const replacement=service(reopened),expected={...state,revision:receipt.revision,budgets:{...state.budgets,[key]:amountMinor}};
     if(!isDeepStrictEqual(replacement.snapshot(),expected)){await replacement.close();throw Error('Budget readback mismatch.');}
     await finance.close();finance=replacement;store=reopened;record=persisted;discardPreview();cursors.clear();await current();
     return {revision:receipt.revision,month:params.month,currency:params.currency,category:params.category,amountMinor,formattedAmount:formatOrdinaryMoney(amountMinor,params.currency)};
    }catch{uncertain=true;throw error('unknown');}
   }
   if(params.operation==='overview'||params.operation==='question'){
    const question=params.operation==='question',fields=question?['operation','revision','month','currency','topic']:['operation','revision','month','currency'];
    if(!exact(params,fields)||!Number.isSafeInteger(params.revision)||typeof params.month!=='string'||!/^\d{4}-(0[1-9]|1[0-2])$/.test(params.month)||typeof params.currency!=='string'||!/^[A-Z]{3}$/.test(params.currency)||question&&!['spending','recurring','duplicates','balances'].includes(params.topic))throw error('rejected');
    if(params.revision!==state.revision)throw error('stale');
    const summary=await readSummary();
    if(question){
     if(nativeProjection&&composeNativeAnswer){
      let amounts;
      switch(params.topic){
       case 'recurring': amounts=summary.recurring.map(r=>r.amountMinor);break;
       case 'duplicates': amounts=summary.possibleDuplicates.map(r=>r.amountMinor);break;
       case 'balances': amounts=summary.netWorth===null?[]:[summary.assets,summary.debt,summary.netWorth];break;
       default: amounts=[summary.spending,summary.income,summary.cashFlow,summary.previousSpending,...summary.categories.slice(0,5).map(r=>r.amountMinor)];
      }
      // Intl belongs to the bundled runtime. Preserve both signs of zero in
      // the lookup because JavaScript's numeric Map keys otherwise merge them.
      const formatted={};
      for(const amount of amounts){const key=Object.is(amount,-0)?'-0':String(amount);if(!Object.hasOwn(formatted,key))formatted[key]=formatMoney(amount,params.currency);}
      const {answer,omitted}=await composeNativeAnswer(formatted);
      await verifyRead();return {revision:state.revision,month:params.month,currency:params.currency,topic:params.topic,answer,omitted};
     }
     const phrases={spending:'spending',recurring:'recurring bills',duplicates:'duplicate charges',balances:'balances'},bounded={...summary,recurring:summary.recurring.slice(0,30),possibleDuplicates:summary.possibleDuplicates.slice(0,30)};
     const key=params.topic==='recurring'?'recurring':params.topic==='duplicates'?'possibleDuplicates':null;let omitted=key?(summary[key==='recurring'?'recurringCount':'duplicateCount']??summary[key].length)-bounded[key].length:0,answer=financeQuestion(phrases[params.topic],bounded);
     while(Buffer.byteLength(answer)>8192&&key&&bounded[key].length){bounded[key].pop();omitted++;answer=financeQuestion(phrases[params.topic],bounded);}if(Buffer.byteLength(answer)>8192)throw error('unavailable');
     await verifyRead();return {revision:state.revision,month:params.month,currency:params.currency,topic:params.topic,answer,omitted};
    }
    const names=['income','spending','cashFlow','previousSpending','pending','netWorth'],formatted=Object.fromEntries(names.map(key=>[key,summary[key]===null?null:formatOrdinaryMoney(summary[key],params.currency)])),categories=summary.categories.slice(0,10).map(({category,amountMinor})=>({category,amountMinor,formattedAmount:formatOrdinaryMoney(amountMinor,params.currency)}));
    // The original WorkFinance chart uses this exact six-month posted ledger
    // summary. Unknown/unsafe history is unavailable, never manufactured as zero.
    const months=Array.isArray(summary.months)&&summary.months.length===6&&summary.months.every(row=>typeof row.month==='string'&&/^\d{4}-(0[1-9]|1[0-2])$/.test(row.month)&&Number.isSafeInteger(row.income)&&Number.isSafeInteger(row.spending))?summary.months.map(({month,income,spending})=>({month,income,spending,formattedIncome:formatOrdinaryMoney(income,params.currency),formattedSpending:formatOrdinaryMoney(spending,params.currency)})):null;
    // Keep the original same-account grouping/order, amounts and UTC estimate.
    // An unsupported projection is unavailable, not an empty recurring history.
    const recurring=Array.isArray(summary.recurring)&&summary.recurring.every(r=>typeof r.accountId==='string'&&r.accountId.length>0&&r.accountId.length<=250&&!/[\x00-\x1f\x7f]/.test(r.accountId)&&typeof r.merchant==='string'&&r.merchant.length>0&&r.merchant.length<=400&&!/[\x00-\x1f\x7f]/.test(r.merchant)&&r.currency===params.currency&&['Weekly','Monthly'].includes(r.cadence)&&r.estimated===true&&Number.isSafeInteger(r.occurrences)&&r.occurrences>=3&&r.occurrences<=25000&&Number.isSafeInteger(r.amountMinor)&&r.amountMinor>0&&Number.isSafeInteger(r.change)&&typeof r.nextDate==='string'&&/^\d{4}-(0[1-9]|1[0-2])-\d{2}$/.test(r.nextDate))?summary.recurring.slice(0,30).map(r=>({...r,formattedAmount:formatOrdinaryMoney(r.amountMinor,r.currency),formattedChange:formatOrdinaryMoney(r.change,r.currency)})):null;
    const result={revision:state.revision,month:params.month,currency:params.currency,income:summary.income,spending:summary.spending,cashFlow:summary.cashFlow,previousSpending:summary.previousSpending,pending:summary.pending,transactionCount:summary.transactionCount,accountCount:summary.accountCount,unknownBalances:summary.unknownBalances,netWorth:summary.netWorth,formatted,categories,omittedCategories:(summary.categoryCount??summary.categories.length)-categories.length,months,recurring,omittedRecurring:recurring===null?null:(summary.recurringCount??summary.recurring.length)-recurring.length};await verifyRead();return result;
   }
   if(params.operation==='transactions'){
    const keys=['operation','revision',...(params.filter===undefined?[]:['filter']),...(params.cursor===undefined?[]:['cursor'])];
    if(!exact(params,keys)||!Number.isSafeInteger(params.revision)||params.revision!==state.revision)throw error('stale');
    const filter=params.filter===undefined?{query:'',accountId:'',currency:'',flow:'',month:''}:params.filter;
    const fields=['query','accountId','currency','flow','month'];
    if(!filter||!exact(filter,fields)||typeof filter.query!=='string'||filter.query.length>200||
       typeof filter.accountId!=='string'||filter.accountId.length>250||
       typeof filter.currency!=='string'||(filter.currency!==''&&!/^[A-Z]{3}$/.test(filter.currency))||
       typeof filter.month!=='string'||(filter.month!==''&&!/^\d{4}-(0[1-9]|1[0-2])$/.test(filter.month))||
       !['','expense','income','transfer','refund'].includes(filter.flow))throw error('rejected');
    if(nativePage){
     const source=state.transactions;
     if(!orders.has(source))orders.set(source,transactionOrder(source));
     const page=await readNativePage({expectedSha256,order:orders.get(source)});
     if(page!==null){
      if(page.total>source.length||page.indices.some(i=>i>=source.length))throw error('unavailable');
      const rows=page.indices.map(i=>transactionDisplay(source[i]));
      // The ledger keeps original UTF-16 even when the native display must
      // replace a lone surrogate produced by truncation during CSV import.
      for(const row of rows)for(const k of Object.keys(row))if(typeof row[k]==='string')row[k]=row[k].toWellFormed();
      await verifyRead();
      return {revision:state.revision,rows,nextCursor:page.nextCursor,total:page.total,filter};
     }
    }
    const scope=JSON.stringify(fields.map(key=>filter[key]));
    let offset=0;
    if(params.cursor!==undefined){
     const page=cursors.get(params.cursor);
     if(!page||page.revision!==state.revision||page.scope!==scope)throw error('stale');
     cursors.delete(params.cursor);
     offset=page.offset;
    }
    const needle=filter.query.toLowerCase();
    const matched=state.transactions.filter(t=>
     (!filter.currency||t.currency===filter.currency)&&(!filter.month||t.date.startsWith(filter.month))&&
     (!filter.accountId||t.accountId===filter.accountId)&&(!filter.flow||t.flow===filter.flow)&&
     `${t.merchant} ${t.category}`.toLowerCase().includes(needle)
    ).sort((a,b)=>b.date.localeCompare(a.date)||a.id.localeCompare(b.id));
    const rows=matched.slice(offset,offset+25).map(transactionDisplay);
    let nextCursor=null;
    if(offset+rows.length<matched.length){
     if(cursors.size>=8)cursors.delete(cursors.keys().next().value);
     nextCursor=randomUUID();
     cursors.set(nextCursor,{revision:state.revision,scope,offset:offset+rows.length});
    }
    await verify();
    return {revision:state.revision,rows,nextCursor,total:matched.length,filter};
   }
   if(params.operation==='preview'){
    discardPreview();
    if(!exact(params,['operation','text','currency','positive','accountName',...(Object.hasOwn(params,'columns')?['columns']:[])])||(Object.hasOwn(params,'columns')&&!validOrdinaryFinanceColumns(params.columns))||typeof params.text!=='string'||Buffer.byteLength(params.text)>65536||typeof params.currency!=='string'||params.currency.length!==3||!['expense','income'].includes(params.positive)||typeof params.accountName!=='string'||!params.accountName.trim()||params.accountName!==params.accountName.trim()||params.accountName.length>80||/[\x00-\x1f\x7f]/.test(params.accountName))throw error('rejected');
    return previewCsv(params.text,{currency:params.currency,positive:params.positive,accountName:params.accountName,...(params.columns===undefined?{}:{columns:params.columns})},'Pasted transactions.csv');
   }
   if(params.operation==='commit'){
    if(!isDeepStrictEqual(params.columns,preview?.columns)){discardPreview();throw error('rejected');}
    if(!exact(params,['operation','previewId','revision',...(Object.hasOwn(params,'columns')?['columns']:[])])||(Object.hasOwn(params,'columns')&&!validOrdinaryFinanceColumns(params.columns))||typeof params.previewId!=='string'||!Number.isSafeInteger(params.revision)||!preview||params.previewId!==preview.id||params.revision!==preview.revision||params.revision!==state.revision)throw error('rejected');
    const admitted=preview;preview=null;clearTimeout(previewTimer);
    if(admitted.capture||saveNativeImport){
     if(!admitted.capture||!saveNativeImport){admitted.capture?.bytes.fill(0);throw error('rejected');}
     let published=false;
     try{
      const digest=await verify();
      const save=async(bytes,hash)=>{const receipt=await saveNativeImport(bytes,hash);published=true;return receipt;};
      const changed=await publishOrdinaryImport({preview:admitted,state,record,expectedSha256:digest,save,reopen:openStore});
      const next=service(changed.opened);
      await finance.close();finance=next;store=changed.opened;record=changed.persisted;cursors.clear();await current();
      return changed.result;
     }catch(e){if(!published&&(e?.code==='stale'||e?.code==='rejected'))throw e;uncertain=true;throw error('unknown');}
     finally{admitted.capture.bytes.fill(0);}
    }
    await current();await verify();let dispatched=false;
    try{dispatched=true;await finance.command({type:'importCommit',id:admitted.id});await current();const persisted=await disk(),after=snapshot();
     if(!persisted||persisted.revision!==state.revision+1||persisted.transactions.length!==state.transactions.length+admitted.added||!isDeepStrictEqual(persisted.transactions.slice(0,state.transactions.length),state.transactions))throw Error('Finance postimage mismatch.');
     const check=createFinanceService({store:{available:true,read:()=>structuredClone(persisted)},clientFactory:blocked,openExternal:blocked});try{if(!isDeepStrictEqual(check.snapshot(),after))throw Error('Finance readback mismatch.');}finally{await check.close();}
     record=persisted;cursors.clear();await current();return {revision:after.revision,transactionCount:after.transactions.length,added:admitted.added,duplicates:admitted.duplicates};
    }catch(e){if(dispatched){uncertain=true;throw error('unknown');}throw e;}
   }
   throw error('rejected');
  })();try{return await active;}catch(e){if(['csvBegin','csvChunk','csvPreview'].includes(params.operation))fileUpload.clear();throw e;}finally{active=null;busy=false;}
 }
 async function restoreReviewedImport(handoff){
  await current();
  if(preview)throw error('stale');
  const reviewed=restoreNativeImportReview(handoff,record?.revision??0);
  if(reviewed){
   preview=reviewed;previewTimer=setTimeout(discardPreview,Math.max(1,reviewed.capture.expires-Date.now()+1));previewTimer.unref?.();
  }
 }
 return Object.freeze({request,restoreReviewedImport,readBasis:verifyCiphertext,async close(){if(closed)return;closing=true;await active?.catch(()=>{});fileUpload.close();await finance.close();discardPreview();sourceReview=null;clearReview=null;cursors.clear();closed=true;}});
}
