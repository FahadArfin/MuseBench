import {validOrdinaryPreview} from './ordinary-finance-import.mjs';

// A native preview keeps the complete checked rows in the original Rust
// owner. Transfer only its bounded review if a later operation opens the
// compatibility service before the user confirms the import.
export function takeNativeImportHandoff(value,now=Date.now()){
 if(!value||Object.keys(value).sort().join(',')!=='prepared,remainingMs'||!validOrdinaryPreview(value.prepared)||
    !Number.isSafeInteger(value.remainingMs)||value.remainingMs<=0||value.remainingMs>600000)throw Error('Invalid Finance CSV handoff.');
 return {proof:structuredClone(value.prepared.proof),confirmation:structuredClone(value.prepared.confirmation),expires:now+value.remainingMs};
}

export function restoreNativeImportReview(handoff,revision,now=Date.now()){
 if(handoff.proof.revision!==revision)throw Object.assign(Error('Finance import revision changed.'),{code:'stale'});
 if(handoff.expires<=now)return null;
 const {proof,confirmation,expires}=handoff;
 return {id:proof.id,revision:proof.revision,added:proof.added,duplicates:proof.duplicates,columns:proof.columns??undefined,capture:{bytes:Buffer.alloc(0),expires,native:confirmation}};
}
