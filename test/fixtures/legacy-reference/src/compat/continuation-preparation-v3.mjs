// Pure recipe/specification only. No filesystem, source owner, protection or runtime admission.
import {createHash} from 'node:crypto';
import {createWorkDocument} from '../shared/work-documents.mjs';
import {parseFinanceCsv,financeSummary} from '../shared/finance-model.mjs';
import {MEASUREMENT_CONTRACT} from './continuation-measurement-contract.mjs';

const must=(ok,message)=>{if(!ok)throw Error('v3 preparation '+message);};
const freeze=v=>{if(v&&typeof v==='object'){for(const child of Object.values(v))freeze(child);Object.freeze(v);}return v;};
function canonical(v,seen=new Set(),depth=0){
 must(depth<=32,'JSON depth exceeded');
 if(v===null||typeof v==='string'||typeof v==='boolean'||typeof v==='number'&&Number.isFinite(v))return v;
 must(v&&typeof v==='object'&&!seen.has(v)&&Object.getOwnPropertySymbols(v).length===0,'plain acyclic JSON required');
 must(Array.isArray(v)||[Object.prototype,null].includes(Object.getPrototypeOf(v)),'plain JSON required');seen.add(v);
 const result=Array.isArray(v)?v.map(child=>canonical(child,seen,depth+1)):Object.fromEntries(Object.keys(v).sort().map(k=>[k,canonical(v[k],seen,depth+1)]));seen.delete(v);return result;
}
export const preparationV3Hash=value=>createHash('sha256').update(typeof value==='string'?value:JSON.stringify(canonical(value))).digest('hex');
const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&Object.keys(value).every(k=>keys.includes(k));
const itemId=index=>`20261106-0000-4000-8000-${String(index).padStart(12,'0')}`;
const title=index=>`Synthetic library ${String(index).padStart(4,'0')}`;
const kinds=['design','image','slides','document','video','motion'];
const options=freeze({currency:'USD',accountName:'Measurement synthetic transactions',columns:{date:'date',description:'merchant',amount:'amount',category:'category',type:'type'},positive:'expense'});
const accountItem='csv-'+preparationV3Hash(options.accountName+'\0USD').slice(0,24),accountId=accountItem+'-account';
const ranges=[[0,10000],[10000,10000],[20000,5000]];
const merchant=index=>`Synthetic transaction ${Math.floor(index/1000)} row ${String(index).padStart(5,'0')}`;
const compareId=(a,b)=>a.id<b.id?-1:a.id>b.id?1:0;

export function createPreparationV3WorkDocument(index){
 must(Number.isSafeInteger(index)&&index>=0&&index<1000,'Work index outside fixed recipe');
 const source=createWorkDocument(kinds[index%6],{id:itemId(index),title:title(index),now:'2026-11-06T00:00:00.000Z'}),ids=new Map();
 // Frozen against all1,000 legacy continuationDocument outputs. Reproduce its
 // deterministic IDs without importing its I/O/source-owner dependency graph.
 return JSON.parse(JSON.stringify(source).replace(/[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}/g,id=>{if(id===source.id)return id;if(!ids.has(id))ids.set(id,`node-${index}-${ids.size}`);return ids.get(id);}));
}

export function createPreparationV3FinanceBatch(index){
 must(Number.isSafeInteger(index)&&index>=0&&index<3,'Finance batch index outside fixed recipe');
 const [start,count]=ranges[index],lines=Array.from({length:count},(_,i)=>`2026-11-06,${merchant(start+i)},1.23,Measurement,expense`);
 return freeze({id:`finance-${index+1}`,csv:'date,merchant,amount,category,type\n'+lines.join('\n')+'\n'});
}

export function inspectPreparationV3Batches(input){
 must(Array.isArray(input)&&input.length===3,'exact three batches required');
 const rows=[],batches=[],ids=new Set();
 for(let index=0;index<3;index++){
  const actual=input[index],expected=createPreparationV3FinanceBatch(index),[start,count]=ranges[index];
  must(exact(actual,['id','csv'])&&actual.id===expected.id&&typeof actual.csv==='string'&&Buffer.byteLength(actual.csv)<=2*1024*1024,'batch identity/bytes/fields mismatch');
  must(actual.csv===expected.csv,'batch content/hash differs from fixed recipe');
  const parsed=parseFinanceCsv(actual.csv,options);must(parsed.rows.length===count,'batch parsed count mismatch');
  const occurrences=new Map();
  for(const row of parsed.rows){const key=JSON.stringify(row),occurrence=occurrences.get(key)??0;occurrences.set(key,occurrence+1);const id='csv-'+preparationV3Hash(accountId+'\0'+key+'\0'+occurrence);must(!ids.has(id),'batch imported IDs overlap');ids.add(id);rows.push({...row,id,itemId:accountItem,accountId});}
  batches.push({id:actual.id,start,count,bytes:Buffer.byteLength(actual.csv),sha256:preparationV3Hash(actual.csv)});
 }
 must(rows.length===25000&&ids.size===25000,'batch aggregate count mismatch');rows.sort(compareId);
 return freeze({batches,rows,rowsSha256:preparationV3Hash(rows)});
}

let cachedRecipe;
export function createPreparationV3Recipe(){
 if(cachedRecipe)return cachedRecipe;
 const items=Array.from({length:1000},(_,index)=>{const d=createPreparationV3WorkDocument(index);return{index,id:d.id,title:d.title,kind:d.kind,revision:d.revision,documentSha256:preparationV3Hash(d)};});
 const observed=inspectPreparationV3Batches([0,1,2].map(createPreparationV3FinanceBatch)),actions=MEASUREMENT_CONTRACT.actionSets['work-finance-active120'].full120s;
 const queries=domain=>actions.filter(a=>a.operation===domain+'-query').map(a=>{const index=actions.find(b=>b.cycle===a.cycle&&b.operation===domain+'-scroll').value;if(domain==='library'){const item=items[index];must(item&&item.title.includes(a.value),'Work query/target inconsistent');return{cycle:a.cycle,query:a.value,index,id:item.id};}const row=observed.rows.find(r=>r.merchant===merchant(index));must(row&&row.merchant.includes(a.value),'Finance logical query/target inconsistent');return{cycle:a.cycle,query:a.value,index,id:row.id,merchant:row.merchant};});
 const summary=JSON.parse(JSON.stringify(financeSummary({transactions:observed.rows,accounts:[{id:accountId,itemId:accountItem,currency:'USD',type:'imported',balanceMinor:null}],budgets:{}},{month:'2026-11',currency:'USD',today:'2026-11-30'})));
 cachedRecipe=freeze({schemaVersion:3,scope:'deterministic-continuation-preparation-v3',contractId:MEASUREMENT_CONTRACT.id,contractSha256:createHash('sha256').update(JSON.stringify(MEASUREMENT_CONTRACT)).digest('hex'),work:{count:1000,items,itemsSha256:preparationV3Hash(items),queries:queries('library')},finance:{count:25000,currency:'USD',month:'2026-11',today:'2026-11-30',importOptions:options,batches:observed.batches,rowsSha256:observed.rowsSha256,itemId:accountItem,accountId,queries:queries('finance'),summary},limitations:{runtimePreparation:false,protectedStoreProof:false,presentationProof:false}});
 return cachedRecipe;
}

// Contract validation of supplied data, never authentication of a source owner,
// protected store or independently reopened files. Runtime consumers do not exist.
export function createPreparationV3ReceiptValidator(binding){
 const fields=['sessionId','target','sourceSha256','planSha256','recipeSha256'],recipe=createPreparationV3Recipe();
 const isHash=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
 must(exact(binding,fields)&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(binding.sessionId)&&['native','electron'].includes(binding.target)&&fields.slice(2).every(k=>isHash(binding[k])),'exact preparation bindings required');
 must(binding.recipeSha256===preparationV3Hash(recipe),'recipe binding differs from fixed recipe');
 const expected=freeze(structuredClone(binding));let consumed=false;
 return (receipt,observation)=>{
  must(!consumed,'receipt replay rejected');
  must(exact(receipt,['schemaVersion','scope',...fields,'counts','ownerReceipts','observationSha256'])&&receipt.schemaVersion===3&&receipt.scope==='continuation-preparation-v3-receipt','receipt identity/fields mismatch');
  must(fields.every(k=>receipt[k]===expected[k]),'receipt binding mismatch');
  must(exact(receipt.counts,['declared','imported','reopened']),'receipt count fields mismatch');
  for(const stage of ['declared','imported','reopened'])must(exact(receipt.counts[stage],['work','finance'])&&receipt.counts[stage].work===1000&&receipt.counts[stage].finance===25000,'receipt '+stage+' count mismatch');
  must(Array.isArray(receipt.ownerReceipts)&&receipt.ownerReceipts.length===2,'receipt owner set mismatch');
  for(const [index,name]of ['work-preparer','finance-preparer'].entries()){const owner=receipt.ownerReceipts[index];must(exact(owner,['name','status'])&&owner.name===name&&owner.status==='closed','receipt owner not closed/exact');}
  must(exact(observation,['schemaVersion','scope',...fields,'phase','work','finance'])&&observation.schemaVersion===3&&observation.scope==='supplied-preparation-source-observation'&&observation.phase==='reopened','source observation identity/phase mismatch');
  must(fields.every(k=>observation[k]===expected[k]),'source observation binding mismatch');
  must(exact(observation.work,['items'])&&Array.isArray(observation.work.items)&&observation.work.items.length===1000,'Work source observation count/fields mismatch');
  must(preparationV3Hash(observation.work.items)===recipe.work.itemsSha256,'Work source observation differs from fixed recipe');
  must(exact(observation.finance,['rows','summary'])&&Array.isArray(observation.finance.rows)&&observation.finance.rows.length===25000,'Finance source observation count/fields mismatch');
  const rows=observation.finance.rows;
  must(rows.every(row=>exact(row,['id','itemId','accountId','date','merchant','amountMinor','currency','category','flow','pending']))&&new Set(rows.map(r=>r.id)).size===25000,'Finance source observation row identity/fields mismatch');
  must(preparationV3Hash([...rows].sort(compareId))===recipe.finance.rowsSha256,'Finance source rows differ from fixed recipe');
  must(preparationV3Hash(observation.finance.summary)===preparationV3Hash(recipe.finance.summary),'Finance source summary differs from fixed month/currency');
  must(isHash(receipt.observationSha256)&&receipt.observationSha256===preparationV3Hash(observation),'receipt/source observation hash mismatch');
  const result=freeze({status:'contract-consistent-supplied-observations',observedCounts:{work:observation.work.items.length,finance:rows.length},receiptSha256:preparationV3Hash(receipt),sourceAuthenticated:false,protectedStoreVerified:false,runtimeAcceptance:false});
  consumed=true;return result;
 };
}
