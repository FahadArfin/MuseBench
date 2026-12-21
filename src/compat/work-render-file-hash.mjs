import {createHash} from 'node:crypto';
import {open} from 'node:fs/promises';

// Callers establish path ownership. Hash large executables and render outputs
// through one reusable buffer and the same open file for the whole pass.
export async function hashWorkRenderFile(file,{signal,maxBytes=4*1024**3}={}){
 if(!Number.isSafeInteger(maxBytes)||maxBytes<0)throw Error('Invalid Work render file bound.');
 signal?.throwIfAborted();
 const handle=await open(file,'r');
 try{
  const stat=await handle.stat();
  if(!stat.isFile()||stat.size>maxBytes)throw Error('Work render file type or size changed beyond the verification bound.');
  const buffer=Buffer.allocUnsafe(Math.min(stat.size+1,256*1024));
  const digest=createHash('sha256');
  let bytes=0;
  for(;;){
   signal?.throwIfAborted();
   const part=await handle.read(buffer,0,buffer.length,null);
   if(!part.bytesRead)break;
   bytes+=part.bytesRead;
   if(bytes>maxBytes||bytes>stat.size)throw Error('Work render file grew during verification.');
   digest.update(buffer.subarray(0,part.bytesRead));
  }
  signal?.throwIfAborted();
  if(bytes!==stat.size)throw Error('Work render file changed length during verification.');
  return {bytes,sha256:digest.digest('hex')};
 }finally{await handle.close();}
}
