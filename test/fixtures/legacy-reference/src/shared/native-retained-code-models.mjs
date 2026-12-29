import {createHash,randomUUID} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import {identifier} from './native-host-protocol.mjs';
import {
  createOrdinaryCodeRequest, ORDINARY_CODE_METHODS, validateOrdinaryCodeResponse,
} from './native-ordinary-code-protocol.mjs';

const scope='ordinary-code-v1';
const grant='code.ordinary.retained.models.v1';
const methods=['hello','code.runtime.models','messageText.read'];

/** The retained owner supplies its generation, selected target and selection nonce. */
export function createRetainedModelClient({generation,target,selection,exchange,requestId=randomUUID}){
  identifier(generation,'generation');
  const owner=structuredClone(target);
  let ready=false;
  async function request(method,params){
    const id=requestId();identifier(id,'request id');
    const frame=method==='hello'?{protocol:2,generation,kind:'request',requestId:id,method,params}:
      createOrdinaryCodeRequest({generation,requestId:id,method,params,expectedScope:scope});
    const reply=await exchange(frame);
    if(reply?.protocol!==2||reply.generation!==generation||reply.kind!=='response'||reply.requestId!==id||
      reply.method!==method||Object.keys(reply).length!==6||Object.hasOwn(reply,'error')===Object.hasOwn(reply,'result')){
      throw Error('The connected Muse session returned an invalid model response.');
    }
    if(method!=='hello')validateOrdinaryCodeResponse(reply,generation,scope);
    if(reply.error)throw Error('The connected Muse session could not complete this request.');
    return [id,reply.result];
  }
  return {
    async hello(){
      ready=false;
      const [,hello]=await request('hello',{capabilities:[grant]});
      const caps=hello?.capabilities;
      if(hello?.generation!==generation||hello.protocol!==2||caps?.grant!==grant||caps.scope!==scope||
        caps.transport!=='msp'||caps.credentialMode!=='cli-owned'||caps.msp!==true||caps.models!==true||
        caps.appTools!==false||caps.publicWebMcp!==false||caps.externalRuntimeAdapter?.available!==false||
        !isDeepStrictEqual(hello.methods,methods)||!isDeepStrictEqual(caps.methods,methods)||
        !caps.availability||Object.keys(caps.availability).length!==ORDINARY_CODE_METHODS.length||
        !ORDINARY_CODE_METHODS.every(m=>caps.availability[m]?.available===methods.includes(m))){
        throw Error('The connected session did not offer its model grant.');
      }
      ready=true;
    },
    async refresh(){
      if(!ready)throw Error('Negotiate the connected model grant first.');
      const [id,r]=await request('code.runtime.models',{target:owner,expected:{selection}});
      if(r.operationId!==id||r.method!=='code.runtime.models'||!isDeepStrictEqual(r.target,owner)||r.outcome!=='applied'){
        throw Error('Muse could not confirm a model refresh for the selected chat.');
      }
      const catalog=r.value?.catalog,ref=catalog?.models;
      if(!['providerCatalog','bundledCatalog','configCatalog'].includes(catalog?.source)){
        throw Error('Muse did not return a supported model catalog.');
      }
      if(Array.isArray(ref))return catalog;
      if(ref?.kind!=='contentRef'||ref.encoding!=='json'||ref.records<101||ref.records>200||ref.bytes>3*1024*1024){
        throw Error('Muse returned an invalid model catalog reference.');
      }
      let cursor,text='',pages=0;
      do{
        const [,chunk]=await request('messageText.read',{bodyRef:ref.bodyRef,...(cursor?{cursor}:{})});
        if(++pages>384||chunk.kind!=='contentChunk'||chunk.bodyRef!==ref.bodyRef||chunk.encoding!=='json'||
          chunk.hash!==ref.hash||chunk.totalCharacters!==ref.characters||chunk.offset!==text.length||!chunk.text){
          throw Error('The model catalog page does not belong to this refresh.');
        }
        text+=chunk.text;cursor=chunk.nextCursor;
      }while(cursor);
      if(text.length!==ref.characters||Buffer.byteLength(text)!==ref.bytes||createHash('sha256').update(text).digest('hex')!==ref.hash){
        throw Error('The model catalog changed during reading.');
      }
      const rows=JSON.parse(text);
      if(!Array.isArray(rows)||rows.length!==ref.records)throw Error('The model catalog length changed.');
      for(let offset=0;offset<rows.length;offset+=100){
        const value={...r,value:{catalog:{source:catalog.source,models:rows.slice(offset,offset+100)}}};
        validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',requestId:id,method:r.method,result:value},generation,scope);
      }
      return {source:catalog.source,models:rows};
    },
  };
}
