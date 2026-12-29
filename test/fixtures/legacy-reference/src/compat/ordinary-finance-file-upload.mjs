import {createHash,randomUUID} from 'node:crypto';
const MAX=2*1024*1024,CHUNK=32768;
const denied=()=>Object.assign(Error('The selected CSV is unavailable.'),{code:'rejected'});
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
// One bounded in-memory copy of bytes selected by the native held-file owner.
// This owner has no filename/path authority and never writes a Finance store.
export function createOrdinaryFinanceFileUpload(){
 let active,timer,closed=false;
 function clear(){clearTimeout(timer);timer=null;if(active)active.bytes.fill(0);active=null;}
 function arm(){clearTimeout(timer);timer=setTimeout(clear,60000);timer.unref?.();}
 function begin(p,revision){
  if(closed||active||!exact(p,['operation','name','bytes','sha256','revision','currency','positive','accountName','columns'])||typeof p.name!=='string'||!p.name||Buffer.byteLength(p.name)>240||/[\x00-\x1f\x7f/\\:*?"<>|]/.test(p.name)||!p.name.toLowerCase().endsWith('.csv')||!Number.isSafeInteger(p.bytes)||p.bytes<1||p.bytes>MAX||!/^[a-f0-9]{64}$/.test(p.sha256??'')||p.revision!==revision)throw denied();
  active={id:randomUUID(),bytes:Buffer.alloc(p.bytes),offset:0,sha256:p.sha256,revision,name:p.name,options:{currency:p.currency,positive:p.positive,accountName:p.accountName,columns:structuredClone(p.columns)}};arm();return {transferId:active.id};
 }
 function chunk(p){
  try{if(closed||!active||!exact(p,['operation','transferId','offset','data'])||p.transferId!==active.id||p.offset!==active.offset||!Number.isSafeInteger(p.offset)||typeof p.data!=='string'||p.data.length>Math.ceil(CHUNK/3)*4||!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(p.data))throw denied();
   const part=Buffer.from(p.data,'base64');try{if(!part.length||part.length>CHUNK||part.toString('base64')!==p.data||active.offset+part.length>active.bytes.length)throw denied();part.copy(active.bytes,active.offset);active.offset+=part.length;arm();return {offset:active.offset};}finally{part.fill(0);}
  }catch(e){clear();throw e;}
 }
 function finish(p,revision){
  try{if(closed||!active||!exact(p,['operation','transferId','revision'])||p.transferId!==active.id||p.revision!==revision||revision!==active.revision||active.offset!==active.bytes.length||createHash('sha256').update(active.bytes).digest('hex')!==active.sha256)throw denied();
   let text;try{text=new TextDecoder('utf-8',{fatal:true}).decode(active.bytes);}catch{throw denied();}
   return {text,name:active.name,options:active.options};
  }finally{clear();}
 }
 function cancel(p){if(!exact(p,['operation','transferId'])||!active||p.transferId!==active.id)throw denied();clear();return {cancelled:true};}
 return Object.freeze({begin,chunk,finish,cancel,clear,close(){closed=true;clear();}});
}
