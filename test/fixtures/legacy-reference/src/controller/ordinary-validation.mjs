import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {validateCheckScripts} from '../shared/validation.mjs';
import {projectSummary} from '../compat/rust-code-projection.mjs';
export const ordinaryValidation=Symbol('reviewed ordinary validation profile');
const complete=value=>!value||typeof value!=='object'||value.kind!=='contentRef'&&value.truncated!==true&&Object.values(value).every(complete);
const original=(state,owner)=>{const p=state.projects.find(p=>p.id===owner?.projectId);return p?{id:p.id,root:p.root,scripts:structuredClone(p.scripts??{}),validationScripts:structuredClone(p.validationScripts),taskRevision:state.task?.id===owner.taskId?state.task.revision:null}:null;};
export function captureOrdinaryValidation(state,selection,response){
 const source=original(state,selection.target),p=state.projects.find(p=>p.id===selection.target?.projectId),row=response.projects?.items?.find(row=>row.id===p?.id);
 if(!source||!row||!complete(row)||Buffer.byteLength(JSON.stringify(source))>CODE_PAGE_BYTES||!isDeepStrictEqual(row,projectSummary(p)))return null;
 return{selection:structuredClone(selection),source};
}
export function assertOrdinaryValidation(params,review,state,selection){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.selection,selection)||!isDeepStrictEqual(params.target,selection.target)||params.expected.selection!==selection.selection||params.projectId!==selection.target?.projectId||!isDeepStrictEqual(review.source,original(state,selection.target)))throw codeError('stale','Reload the complete current project scripts, source revision and validation profile before saving.');
 validateCheckScripts(params.scripts);
 if(params.scripts.some(name=>!Object.hasOwn(review.source.scripts,name)))throw codeError('invalid','Choose configured package scripts only.');
}
