import {randomUUID,createHash} from 'node:crypto';
import {validateWorkDocument} from '../shared/work-documents.mjs';
import {workFault as fault} from '../shared/native-work-protocol.mjs';
import {EDITOR_DRAFT_BYTES} from '../shared/native-editor-protocol.mjs';

const digest=text=>createHash('sha256').update(text).digest('hex');
/** Volatile host memory only. A WebView revoke releases reservations, never drafts.
 * No disk writes, page-chosen owners, eviction, or automatic mutation replay. */
export function createHostRetainedDrafts(){
  const drafts=new Map(),stages=new Map(),owners=new Set();
  const owned=r=>[...drafts.values()].find(d=>d.owner===r.context.ownerId);
  const used=()=>[...drafts.values()].reduce((sum,d)=>sum+d.bytes,0)+[...stages.values()].reduce((sum,s)=>sum+s.reserved,0);
  function stage(r,handle){const s=stages.get(handle);if(!s||s.owner!==r.context.ownerId)throw fault('denied','Draft transfer is not current.');return s;}
  function list(r,{kind}){
    if(kind!==r.kind||r.savedRevision===null)throw fault('denied','Recovery requires the current authoritative item kind and revision.');
    // Acquisition is a host decision, scoped to an inactive owner's matching base.
    // The draft itself remains intact until a fully validated replacement is retained.
    if(!owned(r)&&!r.recoveryChosen){const match=[...drafts.values()].reverse().find(d=>d.itemId===r.itemId&&d.kind===kind&&d.baseRevision===r.savedRevision&&!owners.has(d.owner));if(match){match.owner=r.context.ownerId;r.recoveryDraftId=match.id;}r.recoveryChosen=true;}
    return [...drafts.values()].filter(d=>d.itemId===r.itemId&&d.kind===kind).map(d=>({draftId:d.id,kind:d.kind,baseRevision:d.baseRevision,editSequence:d.editSequence,totalBytes:Buffer.byteLength(d.text),sha256:digest(d.text),recoverable:d.owner===r.context.ownerId}));
  }
  function readChunk(r,{draftId,cursor}){
    const d=drafts.get(draftId);if(!d||d.itemId!==r.itemId||d.kind!==r.kind)throw fault('denied','Recovery draft is outside the current item.');
    const bytes=Buffer.from(d.text);if(cursor>=bytes.length||cursor>0&&(bytes[cursor]&0xc0)===0x80)throw fault('stale','Invalid recovery cursor.');
    let end=Math.min(cursor+64*1024,bytes.length);while(end<bytes.length&&(bytes[end]&0xc0)===0x80)end--;
    return {text:bytes.subarray(cursor,end).toString('utf8'),nextCursor:end<bytes.length?end:null};
  }
  function begin(r,p){
    if(p.kind!==r.kind||p.baseRevision!==r.savedRevision||p.editSequence!==r.editSequence+1||r.outcomeUnknown)throw fault('stale','Draft does not match the current editor base and sequence.');
    if([...stages.values()].some(s=>s.owner===r.context.ownerId))throw fault('rejected','An editor draft proposal is already pending.');
    // Reserve revision digit growth before admitting the document. A real commit
    // can then rebase this owner without any post-acceptance capacity failure.
    const previous=owned(r),existingText=previous&&previous.baseRevision===p.baseRevision&&Buffer.byteLength(previous.text)===p.totalBytes&&digest(previous.text)===p.sha256?previous.text:undefined;
    const allocation=existingText===undefined?p.totalBytes+16:previous.bytes,reserved=existingText===undefined?allocation:0;
    if(used()+reserved>EDITOR_DRAFT_BYTES||drafts.size+stages.size>=8)throw fault('rejected','Host retained draft capacity budget is exhausted. Save or resolve a retained draft before editing.');
    const handle=randomUUID();stages.set(handle,{...p,handle,owner:r.context.ownerId,itemId:r.itemId,cursor:0,characterCursor:0,parts:[],existingText,allocation,reserved});return {handle};
  }
  function chunk(r,p){const s=stage(r,p.handle),size=Buffer.byteLength(p.text);if(p.cursor!==s.cursor)throw fault('stale','Draft chunk cursor is stale.');if(s.cursor+size>s.totalBytes)throw fault('rejected','Draft chunk exceeds declared bytes.');if(s.existingText===undefined)s.parts.push(p.text);else if(s.existingText.slice(s.characterCursor,s.characterCursor+p.text.length)!==p.text)throw fault('rejected','Recovery bytes differ from retained reservation.');s.cursor+=size;s.characterCursor+=p.text.length;return {nextCursor:s.cursor};}
  function finish(r,p){
    // Reprove an acquired, already complete entry without allocating a ninth
    // distinct draft. This one-use path never accepts or replaces caller bytes.
    if(p.handle===r.recoveryDraftId){
      const d=drafts.get(p.handle);
      if(!d||d.owner!==r.context.ownerId||d.itemId!==r.itemId||d.kind!==r.kind||d.baseRevision!==r.savedRevision||r.editSequence!==0||r.retainedSequence!==null||r.outcomeUnknown||r.pendingMutations||r.transfers.size||[...stages.values()].some(s=>s.owner===r.context.ownerId))throw fault('denied','Existing retained draft acquisition is not current.');
      r.recoveryDraftId=null;d.editSequence=1;r.editSequence=1;r.retainedSequence=1;r.dirty=true;
      return {acknowledged:true,editSequence:1,retained:true};
    }
    const s=stage(r,p.handle);if(s.cursor!==s.totalBytes)throw fault('rejected','Draft transfer is incomplete.');
    const text=s.existingText??s.parts.join('');if(digest(text)!==s.sha256)throw fault('rejected','Draft digest mismatch.');
    let document;try{document=validateWorkDocument(JSON.parse(text));}catch{throw fault('rejected','Draft document is invalid.');}
    if(document.id!==r.itemId||document.kind!==r.kind||document.revision!==s.baseRevision||r.savedRevision!==s.baseRevision||s.editSequence!==r.editSequence+1)throw fault('stale','Draft document identity or revision changed.');
    const previous=owned(r),id=previous?.id??randomUUID();
    drafts.set(id,{id,owner:r.context.ownerId,itemId:r.itemId,kind:r.kind,baseRevision:s.baseRevision,editSequence:s.editSequence,text,bytes:s.allocation});stages.delete(p.handle);
    r.editSequence=s.editSequence;r.retainedSequence=s.editSequence;r.dirty=true;
    return {acknowledged:true,editSequence:s.editSequence,retained:true};
  }
  return {list,readChunk,register:r=>owners.add(r.context.ownerId),revoke(r){owners.delete(r.context.ownerId);for(const [id,s]of stages)if(s.owner===r.context.ownerId)stages.delete(id);},
    request(r,method,p){if(method==='editor.draft.list')return list(r,p);if(method==='editor.draft.readChunk')return readChunk(r,p);if(method==='editor.draft.begin')return begin(r,p);if(method==='editor.draft.chunk')return chunk(r,p);if(method==='editor.draft.finish')return finish(r,p);stage(r,p.handle);stages.delete(p.handle);return {cancelled:true};},
    pending:r=>[...stages.values()].filter(s=>s.owner===r.context.ownerId).length,
    observeCommit(r,sequence,revision){const d=owned(r);if(!d||d.editSequence!==sequence)return;const document=JSON.parse(d.text);document.revision=revision;d.text=JSON.stringify(document);d.baseRevision=revision;},
    removeCommitted(r){const d=owned(r);if(d&&d.editSequence===r.savedSequence&&d.editSequence===r.retainedSequence)drafts.delete(d.id);},
    shutdownState(){return {retainedDrafts:drafts.size,pendingDrafts:stages.size,retainedBytes:used(),blocked:drafts.size>0||stages.size>0};},
  };
}
