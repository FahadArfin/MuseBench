import {workFault} from './native-work-protocol.mjs';
export const EDITOR_CONTEXT_METHODS=Object.freeze(['editor.context.brands','editor.context.prepareBrand','editor.context.presenterDisplays','editor.context.presenterOpen','editor.context.presenterSlide','editor.context.presenterClose','editor.context.presenterRevoke']);
const fields={
 'editor.context.brands':[],
 'editor.context.prepareBrand':['nonce','brandId','revision','editSequence','documentSha256'],
 'editor.context.presenterDisplays':[],
 'editor.context.presenterOpen':['revision','editSequence','documentSha256','displayId','index'],
 'editor.context.presenterSlide':['nonce','revision','editSequence','documentSha256','index'],
 'editor.context.presenterClose':['nonce','revision','editSequence','documentSha256'],
 'editor.context.presenterRevoke':[],
};
export function validateEditorContext(method,value){
 const keys=fields[method];if(!keys||!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).length!==keys.length||keys.some(key=>!Object.hasOwn(value,key)))throw workFault('rejected','Invalid editor context fields.');
 for(const key of ['revision','editSequence','index'])if(key in value&&(!Number.isSafeInteger(value[key])||value[key]<0))throw workFault('rejected','Invalid editor context sequence.');
 if('documentSha256'in value&&!/^[a-f0-9]{64}$/.test(value.documentSha256)||'displayId'in value&&!Number.isSafeInteger(value.displayId)||'nonce'in value&&(typeof value.nonce!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(value.nonce))||'brandId'in value&&(typeof value.brandId!=='string'||!value.brandId||value.brandId.length>100))throw workFault('rejected','Invalid editor context identity.');
 return value;
}
