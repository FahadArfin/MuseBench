import {isDeepStrictEqual} from 'node:util';
import {codeError,CODE_PAGE_BYTES} from '../shared/native-code-protocol.mjs';
import {planSidebarMove,sidebarSort} from '../shared/sidebar-order.mjs';
const identity=state=>({projects:state.projects.map(({id,root})=>({id,root})),tasks:state.tasks.map(({id,projectId,archived,pinned,updatedAt})=>({id,projectId,archived,pinned,updatedAt})),orders:state.sidebarOrder??{}});
export function captureOrdinarySidebar(state,selection){const value=identity(state);return Buffer.byteLength(JSON.stringify(value))<=CODE_PAGE_BYTES?{selection:structuredClone(selection),value}:null;}
export function assertOrdinarySidebar(params,review,state,selection){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.selection,selection)||params.expected.selection!==selection.selection||!isDeepStrictEqual(params.target,selection.target)||!isDeepStrictEqual(review.value,identity(state)))throw codeError('stale','Reload the current project and chat order.');
 const owner=selection.target;
 if(!owner||!(params.kind==='project'&&params.id===owner.projectId&&params.section==='projects'&&params.projectId===undefined||params.kind==='chat'&&params.id===owner.taskId&&params.section==='project'&&params.projectId===owner.projectId))throw codeError('unavailable','Only ordering the selected project or chat within its current project is available.');
 return planSidebarMove(state.projects,state.tasks,state.sidebarOrder,params).orders;
}
// Explicit saved ordering wins. Without a project order, keep the original
// selected-project-first fallback so a global-search destination is visible in
// the first project page and later cursor pages do not duplicate it.
export const hasOrdinaryProjectOrder=state=>Array.isArray(state.sidebarOrder?.projects)&&state.sidebarOrder.projects.length>0;
// Chat collections always retain their source sort and any explicit order.
export function ordinarySidebarState(state){
 return{...state,projects:sidebarSort(state.projects,state.sidebarOrder?.projects),tasks:state.projects.flatMap(project=>sidebarSort(state.tasks.filter(t=>t.projectId===project.id).sort((a,b)=>(b.updatedAt??'').localeCompare(a.updatedAt??'')),state.sidebarOrder?.['project:'+project.id]))};
}
