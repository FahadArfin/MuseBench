// Builds the existing native Sites preview representation using the original
// custom-scheme handler. The caller retains and revalidates its own selected
// site/profile authority before and after this read; this is not an owner.
import {randomUUID,createHash} from 'node:crypto';
import {sitePreviewUrl,isSitePreviewUrl,createSitePreviewHandler} from '../../electron/sites-protocol.mjs';

export async function prepareSitePreviewBundle({bundle,siteId,draftHash,previewUrl}){
 const handler=createSitePreviewHandler({getBundle:async()=>bundle}),resources=[],buffers=[],headersByMime=new Map();
 for(const file of bundle.files){
  const url=sitePreviewUrl(siteId,draftHash,file.path);if(!isSitePreviewUrl(url))return null;let headers=headersByMime.get(file.mime);
  if(!headers){const response=await handler(new Request(url,{method:'HEAD'}));if(response.status!==200)return null;headers=Object.fromEntries(response.headers);headersByMime.set(file.mime,headers);}
  const buffer=Buffer.from(file.data,'base64');resources.push({url,headers,bytes:buffer.length,sha256:createHash('sha256').update(buffer).digest('hex')});buffers.push(buffer);
 }
 return {manifest:{id:randomUUID(),expiresAt:Date.now()+120000,url:previewUrl,hash:bundle.hash,resources},buffers};
}
