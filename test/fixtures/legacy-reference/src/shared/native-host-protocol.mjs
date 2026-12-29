// Private portable pilot protocol. Never send controller state through this codec directly.
export const PROTOCOL=1;
export const MAX_FRAME_BYTES=1024*1024,MAX_QUEUE_BYTES=8*1024*1024,MAX_IN_FLIGHT=32;
export const METHODS=Object.freeze(['hello','snapshot.read','history.read','messageText.read','draft.save','state.ack','shutdown']);
export class HostError extends Error{constructor(code,message){super(message);this.name='HostError';this.code=code;}}
export const reject=message=>new HostError('rejected',message);
export function revision(value){
 if(typeof value!=='string'||!/^(0|[1-9][0-9]{0,19})$/.test(value))throw reject('Invalid u64 revision.');
 const parsed=BigInt(value);if(parsed>18446744073709551615n)throw reject('Invalid u64 revision.');return parsed;
}
export function identifier(value,label='identity'){
 if(typeof value!=='string'||!value.length||value.length>200||/[\u0000-\u001f]/.test(value))throw reject('Invalid '+label+'.');return value;
}
export function encodeFrame(value){
 const payload=Buffer.from(JSON.stringify(value),'utf8');if(!payload.length||payload.length>MAX_FRAME_BYTES)throw reject('Frame exceeds 1 MiB.');
 const frame=Buffer.allocUnsafe(payload.length+4);frame.writeUInt32LE(payload.length);payload.copy(frame,4);return frame;
}
// Private secret-bearing frames must not use encodeFrame's intermediate payload.
// JSON strings are immutable in JavaScript; these helpers create no mutable
// sizing copy and own only the returned final frame, which its caller must wipe.
function sensitiveJson(value){
 const text=JSON.stringify(value),bytes=Buffer.byteLength(text,'utf8');
 if(!bytes||bytes>MAX_FRAME_BYTES)throw reject('Frame exceeds 1 MiB.');
 return {text,bytes};
}
export function frameByteLength(value){return sensitiveJson(value).bytes+4;}
export function encodeSensitiveFrame(value){
 const {text,bytes}=sensitiveJson(value);let frame;
 try{frame=Buffer.allocUnsafe(bytes+4);frame.writeUInt32LE(bytes);if(frame.write(text,4,bytes,'utf8')!==bytes)throw reject('Incomplete sensitive frame.');return frame;}
 catch(error){frame?.fill(0);throw error;}
}
export class FrameDecoder{
 #header=Buffer.alloc(4);#headerBytes=0;#body=null;#bodyBytes=0;#failed=false;#wipeBodies=false;
 constructor({wipeBodies=false}={}){this.#wipeBodies=wipeBodies===true;}
 push(chunk){
  if(this.#failed)throw reject('Decoder disconnected.');const messages=[];let offset=0;
  try{while(offset<chunk.length){
   if(!this.#body){const n=Math.min(4-this.#headerBytes,chunk.length-offset);chunk.copy(this.#header,this.#headerBytes,offset,offset+n);offset+=n;this.#headerBytes+=n;if(this.#headerBytes<4)continue;
    const size=this.#header.readUInt32LE();if(!size||size>MAX_FRAME_BYTES)throw reject('Invalid frame length.');this.#body=Buffer.allocUnsafe(size);this.#bodyBytes=0;
   }
   const n=Math.min(this.#body.length-this.#bodyBytes,chunk.length-offset);chunk.copy(this.#body,this.#bodyBytes,offset,offset+n);offset+=n;this.#bodyBytes+=n;
   if(this.#bodyBytes===this.#body.length){const text=new TextDecoder('utf-8',{fatal:true}).decode(this.#body),value=JSON.parse(text);if(!value||Array.isArray(value)||typeof value!=='object')throw reject('Frame must be a JSON object.');messages.push(value);if(this.#wipeBodies)this.#body.fill(0);this.#body=null;this.#bodyBytes=0;this.#headerBytes=0;}
  }return messages;}catch(error){this.#failed=true;if(this.#wipeBodies)this.#body?.fill(0);this.#body=null;throw reject(error instanceof HostError?error.message:'Invalid UTF-8 or JSON frame.');}
 }
 finish(){if(this.#headerBytes||this.#body){if(this.#wipeBodies)this.dispose();throw reject('Truncated protocol frame.');}}
 dispose(){if(this.#wipeBodies)this.#body?.fill(0);this.#body=null;this.#bodyBytes=0;this.#headerBytes=0;this.#failed=true;}
}
export function validateRequest(value,generation){
 if(value.protocol!==PROTOCOL||value.generation!==generation||value.kind!=='request')throw reject('Protocol or launch generation mismatch.');
 identifier(value.requestId,'request ID');if(!METHODS.includes(value.method))throw reject('Method is not allowed.');
 if(!value.params||typeof value.params!=='object'||Array.isArray(value.params))throw reject('Invalid request parameters.');
 const fields={'hello':['capabilities'],'snapshot.read':[],'history.read':['taskId','cursor','pageSize'],'messageText.read':['bodyRef','cursor'],'draft.save':['projectId','taskId','text','expectedDraftRevision'],'state.ack':['revision'],'shutdown':['reason']};
 if(Object.keys(value).some(k=>!['protocol','generation','requestId','kind','method','params'].includes(k))||Object.keys(value.params).some(k=>!fields[value.method].includes(k)))throw reject('Unknown protocol field.');return value;
}
export function utf8Prefix(text,maxBytes){
 // Code-point iteration prevents cutting either half of a surrogate pair.
 let bytes=0,end=0;for(const point of text){const size=Buffer.byteLength(point);if(bytes+size>maxBytes)break;bytes+=size;end+=point.length;}return text.slice(0,end);
}
