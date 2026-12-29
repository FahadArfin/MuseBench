import {createHash,randomUUID} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import {identifier} from './native-host-protocol.mjs';
import {createOrdinaryCodeRequest,ORDINARY_CODE_METHODS,validateOrdinaryCodeResponse} from './native-ordinary-code-protocol.mjs';

const scope='ordinary-code-v1';
export function retainedActionClient({generation,params,exchange,requestId=randomUUID,method,grant,validateReply,validateEvidence,inspection=false,restricted=false,commandReceipt=true,sessionMatches=(v,p)=>v?.sessionId===p.sessionId}){
  identifier(generation,'generation');
  const reviewed=structuredClone(params),methods=['hello',method,...(inspection?['messageText.read']:[])];
  const references=new Map();
  let ready=false,submitted=false;
  async function call(name,p){
    const id=requestId();identifier(id,'request id');
    const frame=name==='hello'?{protocol:2,generation,kind:'request',requestId:id,method:name,params:p}:
      createOrdinaryCodeRequest({generation,requestId:id,method:name,params:p,expectedScope:scope});
    const response=await exchange(frame);
    if(response?.protocol!==2||response.kind!=='response'||response.generation!==generation||response.method!==name||
      response.requestId!==id||Object.keys(response).length!==6||Object.hasOwn(response,'result')===Object.hasOwn(response,'error')){
      throw Error('The Muse connection returned an unrelated response.');
    }
    if(name==='messageText.read')validateOrdinaryCodeResponse(response,generation,scope);
    else if(name!=='hello')validateReply(response,generation);
    if(response.error)throw Error('The current Muse session could not accept this request.');
    return [id,response.result];
  }
  return {
    async hello(){
      ready=false;const [,value]=await call('hello',{capabilities:[grant]});
      const caps=value?.capabilities;
      if(value?.protocol!==2||value.generation!==generation||caps?.grant!==grant||caps.scope!==scope||
        caps.credentialMode!=='cli-owned'||caps.transport!==(restricted?'exec':'msp')||caps.msp!==!restricted||caps.models!==false||
        caps.appTools!==false||caps.publicWebMcp!==false||caps.externalRuntimeAdapter?.available!==false||
        !isDeepStrictEqual(value.methods,methods)||!isDeepStrictEqual(caps.methods,methods)||
        !caps.availability||Object.keys(caps.availability).length!==ORDINARY_CODE_METHODS.length||
        !ORDINARY_CODE_METHODS.every(m=>caps.availability[m]?.available===methods.includes(m))){
        throw Error('The selected session did not offer the reviewed action.');
      }
      ready=true;
    },
    async submit(){
      if(!ready||submitted)throw Error('This action requires an unused reviewed grant.');
      submitted=true;
      const [id,result]=await call(method,reviewed);
      if(result.operationId!==id||result.method!==method||!isDeepStrictEqual(result.target,reviewed.target)){
        throw Error('The receipt belongs to a different operation.');
      }
      if(!['applied','rejected','unknown'].includes(result.outcome)||
        (result.outcome==='applied'?result.error!==undefined:result.value!==undefined||!result.error)){
        throw Error('The action receipt has inconsistent evidence.');
      }
      if(result.outcome==='applied'){
        const v=result.value;
        const commandVerified=!commandReceipt||inspection||restricted||v?.taskId===reviewed.taskId&&(method==='code.session.compact'||v.status==='accepted')&&
          /^[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(v.commandId);
        if(!commandVerified||!sessionMatches(v,reviewed)||!validateEvidence(v,reviewed)){
          throw Error('Muse did not confirm the reviewed action.');
        }
        if(inspection){
          const items=v.data.history.items;
          for(const ref of Array.isArray(items)?items.map(row=>row.text):[items]){
            if(ref?.kind==='contentRef')references.set(ref.bodyRef,structuredClone(ref));
          }
        }
      }
      return result;
    },
    ...(inspection?{async readContent(bodyRef){
      const ref=references.get(bodyRef);
      if(!ready||!ref||ref.bytes>1024*1024||ref.characters>1024*1024)throw Error('Review this child activity first.');
      let cursor,text='',pages=0;
      do{
        const [,chunk]=await call('messageText.read',{bodyRef,...(cursor?{cursor}:{})});
        if(++pages>256||chunk.kind!=='contentChunk'||chunk.bodyRef!==bodyRef||chunk.encoding!==ref.encoding||
          chunk.hash!==ref.hash||chunk.totalCharacters!==ref.characters||chunk.offset!==text.length||!chunk.text||
          text.length+chunk.text.length>ref.characters)throw Error('The child activity page does not match its review.');
        text+=chunk.text;cursor=chunk.nextCursor;
      }while(cursor);
      if(text.length!==ref.characters||Buffer.byteLength(text)!==ref.bytes||createHash('sha256').update(text).digest('hex')!==ref.hash){
        throw Error('The child activity changed during reading.');
      }
      if(ref.encoding==='utf8'){
        if(text.length>8192)throw Error('Invalid child activity text.');
        return text;
      }
      const rows=JSON.parse(text);
      const allowed=new Set(['itemId','kind','status','tool','text','shortened','recordedAt']);
      const rowValid=r=>r&&typeof r==='object'&&!Array.isArray(r)&&Object.keys(r).every(k=>allowed.has(k))&&
        typeof r.itemId==='string'&&r.itemId.length>0&&r.itemId.length<=200&&typeof r.kind==='string'&&r.kind.length<=200&&
        typeof r.text==='string'&&r.text.length<=8192&&typeof r.shortened==='boolean'&&
        ['status','tool'].every(k=>r[k]===undefined||typeof r[k]==='string'&&r[k].length<=200)&&
        (r.recordedAt===undefined||typeof r.recordedAt==='string'&&Number.isFinite(Date.parse(r.recordedAt)));
      if(!Array.isArray(rows)||rows.length!==ref.records||rows.length>200||!rows.every(rowValid))throw Error('Invalid child activity history.');
      return rows;
    }}:{})
  };
}
