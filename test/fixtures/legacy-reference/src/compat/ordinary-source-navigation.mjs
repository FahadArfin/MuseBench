import {codeError} from '../shared/native-code-protocol.mjs';
import {createHash} from 'node:crypto';
const hash=text=>createHash('sha256').update(text).digest('hex');
const sourcePath=path=>/\.(?:[cm]?[jt]s|[jt]sx)$/i.test(path);
export function createOrdinarySourceNavigation({source,check,reviewedFile}){
 let opened=null,links=null;
 const fail=(code='stale')=>{throw codeError(code,'Review the current project source file again. Local navigation reads only bounded original JavaScript or TypeScript files.');};
 async function inspect(p,binding){
  if(p.text!==''||p.annotations?.length||p.files.length!==1||p.taskId!==binding.owner.taskId||p.projectId!==binding.owner.projectId)fail('unavailable');
  const file=p.files[0];if(!sourcePath(file.path)||!reviewedFile(file,binding))fail('unavailable');
  const retained=links?.binding.key===binding.key&&links.paths.has(file.path)?links:null;
  const verifyLinks=async()=>{if(retained){try{await source.semanticNavigate(retained.query,{expectedFile:retained.file,expectedSnapshot:retained.snapshot});await check(binding);}catch{if(links===retained){links=null;opened=null;}fail();}}};
  await check(binding);await verifyLinks();
  const value=await source.inspectContext(p);await check(binding);
  const attachment=value.attachments?.find(row=>row.path===file.path&&row.hash===file.hash);
  if(value.attachments?.length!==1||!attachment||typeof attachment.text!=='string'||!attachment.text.isWellFormed()||Buffer.byteLength(attachment.text)>12000||attachment.text.split('\n').length>500||hash(attachment.text)!==file.hash)fail('unavailable');
  await verifyLinks();await check(binding);
  // Preserve the original context facts/prompt. The file index is projected to
  // the single selected source file; it does not grant arbitrary file opening.
  return {value:{...value,files:value.files.filter(row=>row.path===file.path&&row.hash===file.hash)},commit(){opened={binding,file:structuredClone(file),text:attachment.text};if(!retained)links=null;}};
 }
 async function navigate(p,binding){
  const retained=opened;if(!retained||retained.binding.key!==binding.key||p.projectId!==binding.owner.projectId||p.path!==retained.file.path)fail();
  await check(binding);
  const value=await source.semanticNavigate(p,{expectedFile:retained.file});await check(binding);
  // Verify the exact file still matches the displayed bytes after the worker
  // finishes. Query positions are one-based UTF-16, as in the original engine.
  const context=await source.inspectContext({projectId:p.projectId,taskId:binding.owner.taskId,text:'',files:[retained.file],annotations:[]});await check(binding);
  if(opened!==retained||context.attachments?.[0]?.text!==retained.text)fail();
  return{value,commit(){links={binding,file:retained.file,query:structuredClone(p),snapshot:value.snapshot,paths:new Set([...(value.items??[]).map(row=>row.path),...(value.hover?[value.hover.path]:[])])};}};
 }
 return{inspect,navigate,clear(){opened=null;links=null;}};
}
