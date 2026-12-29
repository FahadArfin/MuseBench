import {isDeepStrictEqual} from 'node:util';
import {createHash} from 'node:crypto';
import {fileReferences} from '../shared/chat-context.mjs';
import {imageReferences} from '../shared/code-images.mjs';
import {validateBrowserAnnotations} from '../shared/browser-annotations.mjs';
import {codeError} from '../shared/native-code-protocol.mjs';

// The request carries no image capability: only the selected, re-read source
// draft supplies image metadata. File paths are accepted solely as exact saved
// references; the original controller resolves and verifies their hashes.
export function createOrdinaryDraftContext({source,readPromptShelf,review,check}){
 const fail=()=>{throw codeError('stale','Reload the exact selected saved draft before inspecting its context.');};
 const sameOwner=(a,b)=>a?.projectId===b?.projectId&&a?.taskId===b?.taskId;
 function matches(p,binding){
  const stamp=review();
  if(!stamp||!sameOwner(stamp.owner,binding.owner)||stamp.selection!==binding.selection||stamp.epoch!==binding.epoch||p.projectId!==binding.owner.projectId||p.taskId!==binding.owner.taskId)return false;
  try{return typeof stamp.draft.text==='string'&&p.text===stamp.draft.text&&isDeepStrictEqual(p.files,fileReferences(stamp.draft.files??[]))&&isDeepStrictEqual(p.annotations,validateBrowserAnnotations(stamp.draft.annotations??[]));}catch{return false;}
 }
 async function inspect(p,binding){
  const stamp=review();if(typeof readPromptShelf!=='function'||!stamp||!sameOwner(stamp.owner,binding.owner)||stamp.selection!==binding.selection||stamp.epoch!==binding.epoch||p.projectId!==binding.owner.projectId||p.taskId!==binding.owner.taskId)fail();
  const draft=stamp.draft,files=fileReferences(draft.files??[]),images=imageReferences(draft.images??[]),annotations=validateBrowserAnnotations(draft.annotations??[]);
  if(typeof draft.text!=='string'||p.text!==draft.text||!isDeepStrictEqual(p.files,files)||!isDeepStrictEqual(p.annotations,annotations))fail();
  const verify=async()=>{await check(binding);const current=await readPromptShelf(binding.owner);await check(binding);if(current.draftRevision!==stamp.draftRevision||!isDeepStrictEqual(current.draft,draft)||review()!==stamp)fail();};
  await verify();const args={...p,images};const value=await source.inspectContext(args);await verify();
  const attachments=value.attachments??[];
  if(!Array.isArray(attachments)||attachments.length!==files.length)fail();
  for(const file of files){const rows=attachments.filter(row=>row.path===file.path&&row.hash===file.hash);if(rows.length!==1||typeof rows[0].text!=='string'||createHash('sha256').update(rows[0].text).digest('hex')!==file.hash)fail();}
  // Re-read original source files after composition to catch an external edit
  // even when it does not produce a controller invalidation event.
  const again=await source.inspectContext(args);await verify();
  if(!isDeepStrictEqual(value,again))fail();
  return {value:{...value,files:(value.files??[]).filter(row=>files.some(file=>file.path===row.path&&file.hash===row.hash))}};
 }
 return Object.freeze({inspect,matches});
}
