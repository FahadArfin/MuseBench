import {createHash} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';

export function validOrdinaryPreview(value){
 const fields=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).sort().join(',')===keys;
 const count=(n,min,max)=>Number.isSafeInteger(n)&&n>=min&&n<=max,hash=s=>typeof s==='string'&&/^[0-9a-f]{64}$/.test(s);
 if(!fields(value,'confirmation,negativeZero,proof,sample'))return false;
 const {proof:p,confirmation:c,sample,negativeZero}=value;
 if(!fields(p,'added,bytes,columns,duplicates,id,revision,rows,sha256')||typeof p.id!=='string'||!/^[a-f0-9-]{36}$/.test(p.id)||!hash(p.sha256)||
    !count(p.bytes,1,16*1024*1024)||!count(p.revision,0,Number.MAX_SAFE_INTEGER-1)||!count(p.rows,1,10000)||
    !count(p.added,0,p.rows)||!count(p.duplicates,0,p.rows)||p.added+p.duplicates!==p.rows||
    !fields(c,'accountId,additionsSha256,currency,itemId,label')||!hash(c.additionsSha256)||typeof c.label!=='string'||!c.label||c.label.length>80||
    typeof c.currency!=='string'||!/^[A-Z]{3}$/.test(c.currency)||typeof c.itemId!=='string'||!/^csv-[a-f0-9]{24}$/.test(c.itemId)||c.accountId!==c.itemId+'-account'||
    !Array.isArray(sample)||sample.length!==Math.min(p.rows,6)||!Array.isArray(negativeZero)||negativeZero.length>sample.length||new Set(negativeZero).size!==negativeZero.length)return false;
 return sample.every(r=>fields(r,'accountId,amountMinor,category,currency,date,flow,id,itemId,merchant,pending')&&r.accountId===c.accountId&&r.itemId===c.itemId&&r.currency===c.currency&&
  typeof r.id==='string'&&/^csv-[a-f0-9]{64}$/.test(r.id)&&typeof r.date==='string'&&/^\d{4}-\d{2}-\d{2}$/.test(r.date)&&
  typeof r.category==='string'&&r.category.length<=80&&typeof r.merchant==='string'&&r.merchant.length>0&&r.merchant.length<=180&&
  count(r.amountMinor,-1e11,1e11)&&r.pending===false&&['expense','income','transfer','refund'].includes(r.flow))&&negativeZero.every(i=>count(i,0,sample.length-1)&&sample[i].amountMinor===0);
}

// Retain the original parser output as issued, including its ordered IDs and
// JSON.stringify handling of unpaired UTF-16. Only a digest leaves with preview.
export function captureOrdinaryImport(value,expires){
 const bytes=Buffer.from(JSON.stringify(value));
 if(bytes.length>16*1024*1024){bytes.fill(0);throw Error('CSV preview capacity exceeded.');}
 return {bytes,expires,sha256:createHash('sha256').update(bytes).digest('hex')};
}
export async function transferOrdinaryImport(bytes,expectedSha256,send){
 for(let offset=0;offset<bytes.length;){
  const chunk=bytes.subarray(offset,offset+32768);
  const receipt=await send({phase:'chunk',offset,data:chunk.toString('base64')});
  offset+=chunk.length;
  if(receipt.nextOffset!==offset)throw Error('CSV transfer receipt mismatch.');
 }
 return send({phase:'publish',expectedSha256,at:new Date().toISOString()});
}
export async function publishOrdinaryImport({preview,state,record,expectedSha256,save,reopen}){
 const {capture}=preview;
 if(!capture||Date.now()>capture.expires)throw Object.assign(Error('CSV preview expired.'),{code:'stale'});
 const receipt=await save(capture.bytes,expectedSha256);
 const opened=await reopen(),persisted=opened.read();
 if(!opened.available||opened.ciphertextDigest()!==receipt.sha256||!persisted||receipt.revision!==state.revision+1||receipt.added!==preview.added||receipt.duplicates!==preview.duplicates||persisted.revision!==receipt.revision||receipt.transactionCount!==state.transactions.length+receipt.added)throw Error('CSV import receipt mismatch.');
 const value=capture.native??JSON.parse(capture.bytes);
 let additions;
 if(capture.native){
  // Independently cold-read the exact new rows in source order. Native kept
  // the full reviewed capture and sent only this digest across the boundary.
  additions=persisted.transactions.slice(state.transactions.length);
  if(createHash('sha256').update(JSON.stringify(additions)).digest('hex')!==value.additionsSha256)throw Error('CSV reviewed additions mismatch.');
 }else{
  const known=new Set(state.transactions.map(t=>t.id));
  additions=value.rows.filter(row=>!known.has(row.id));
 }
 const base=record??{version:1,revision:0,clientUserId:persisted.clientUserId,config:null,items:[],accounts:[],transactions:[],budgets:{},link:null};
 if(!record&&(typeof persisted.clientUserId!=='string'||!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(persisted.clientUserId)))throw Error('CSV ledger identity mismatch.');
 const expected={...base,revision:receipt.revision,transactions:[...base.transactions,...additions]};
 if(!base.items.some(i=>i.id===value.itemId)){
  const at=persisted.items?.at(-1)?.lastSync;
  if(typeof at!=='string'||!Number.isFinite(Date.parse(at))||new Date(at).toISOString()!==at)throw Error('CSV import timestamp mismatch.');
  expected.items=[...base.items,{id:value.itemId,source:'csv',institution:value.label,status:'imported',lastSync:at,error:null}];
  expected.accounts=[...base.accounts,{id:value.accountId,itemId:value.itemId,name:value.label,mask:'',type:'imported',currency:value.currency,balanceMinor:null,balanceAt:null}];
 }
 if(additions.length!==receipt.added||!isDeepStrictEqual(persisted,expected))throw Error('CSV import postimage mismatch.');
 return {opened,persisted,result:{revision:receipt.revision,transactionCount:receipt.transactionCount,added:receipt.added,duplicates:receipt.duplicates}};
}
