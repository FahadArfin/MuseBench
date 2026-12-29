import {takeNativeImportHandoff} from './ordinary-finance-import-handoff.mjs';
// The original worker retains its source/read/Finance admission throughout a
// cold read. Opening a full Finance service later must acknowledge precisely
// the protected record that Rust admitted before the service can be returned.
export function createOrdinaryFinanceStateAdmission(assertCurrent,getOwner){
 let cold=false,reviewSources=false,importReview=null;
 return {
  async requireNativeBasis(sourcesReviewed=false,csvReview){
   // Keep the handoff mandatory even if this first request fails its
   // admission check. A later original open must still take the native basis.
   if(cold)throw Error('Finance read ownership changed.');
   cold=true;reviewSources=sourcesReviewed;
   importReview=csvReview===undefined?null:takeNativeImportHandoff(csvReview);
   await assertCurrent();
   if(await getOwner())throw Error('Finance read ownership changed.');
  },
  async read(run){
   await assertCurrent();
   const owner=await getOwner();
   const params=owner?{phase:'read',expectedSha256:await owner.readBasis()}:{phase:'read'};
   const result=await run(params);
   if(!owner&&result!==null)cold=true;
   if(owner)await owner.readBasis();
   await assertCurrent();
   return result;
  },
  async handoff(owner,run){
   if(!cold)return;
   if(typeof run!=='function')throw Error('Finance read handoff is unavailable.');
   await assertCurrent();
   if(reviewSources)await owner.request({operation:'sources'});
   if(importReview)await owner.restoreReviewedImport(importReview);
   const digest=await owner.readBasis();
   if(await run({phase:'handoff',expectedSha256:digest})!==true)throw Error('Finance read handoff was not confirmed.');
   cold=false;reviewSources=false;importReview=null;
  },
 };
}

export function validColdState(value){
 return value===null||value&&typeof value==='object'&&Object.keys(value).sort().join(',')==='accounts,revision,transactionCount'&&
  Number.isSafeInteger(value.revision)&&Array.isArray(value.accounts)&&value.accounts.length<=100&&
  value.accounts.every(row=>row&&typeof row==='object'&&Object.keys(row).sort().join(',')==='currency,id,name'&&
   typeof row.id==='string'&&Buffer.byteLength(row.id)<=250&&typeof row.name==='string'&&Buffer.byteLength(row.name)<=800&&typeof row.currency==='string'&&Buffer.byteLength(row.currency)===3)&&
  Number.isSafeInteger(value.transactionCount)&&value.transactionCount>=0&&value.transactionCount<=25000;
}

export function nativeFinanceOrder(){
 const sort=new Intl.Collator().resolvedOptions();
 return /^en(?:-|$)/.test(sort.locale)&&sort.collation==='default'&&!sort.numeric;
}
export function validColdActivity(value){
 if(value===null)return true;
 if(!value||Object.keys(value).sort().join(',')!=='filter,negativeZero,nextCursor,revision,rows,total'||!Number.isSafeInteger(value.revision)||
    !Number.isSafeInteger(value.total)||value.total<0||value.total>25000||!value.filter||Object.keys(value.filter).sort().join(',')!=='accountId,currency,flow,month,query'||
    !Array.isArray(value.rows)||value.rows.length>Math.min(value.total,25)||!Array.isArray(value.negativeZero)||value.negativeZero.length>value.rows.length||new Set(value.negativeZero).size!==value.negativeZero.length||
    value.nextCursor!==null&&(value.rows.length!==25||typeof value.nextCursor!=='string'||!/^[a-f0-9-]{36}$/.test(value.nextCursor)))return false;
 const string=(v,max)=>typeof v==='string'&&Buffer.byteLength(v)<=max;
 return value.rows.every(r=>r&&Object.keys(r).sort().join(',')==='accountId,amountMinor,category,currency,date,flow,id,merchant,pending'&&
  string(r.id,250)&&string(r.accountId,250)&&string(r.date,32)&&string(r.merchant,800)&&string(r.category,400)&&string(r.currency,3)&&/^[A-Z]{3}$/.test(r.currency)&&
  Number.isSafeInteger(r.amountMinor)&&Math.abs(r.amountMinor)<=1e11&&typeof r.pending==='boolean'&&['income','expense','transfer','refund'].includes(r.flow))&&
  value.negativeZero.every(i=>Number.isSafeInteger(i)&&i>=0&&i<value.rows.length&&value.rows[i].amountMinor===0);
}
