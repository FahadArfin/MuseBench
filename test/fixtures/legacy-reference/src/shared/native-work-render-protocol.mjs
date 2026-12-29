/** Opaque grants are resolved only by the native Work authority. No paths or code cross this wire. */
export const RENDER_CAPABILITIES = Object.freeze(['pptx','docx','scene-raster','scene-pdf','document-pdf','raster-decode','video-encode','motion-frames','presenter','office-reference']);
const fields = Object.freeze({
  pptx:['range'],docx:[],
  'scene-raster':['format','artboardId','width','height','dpi','bleed','margin','quality','background','transparent','cropMarks'],
  'scene-pdf':['artboardId','width','height','dpi','bleed','margin','background','transparent','quality','cropMarks','range'],
  'document-pdf':['range'], 'raster-decode':['assetId','maxThumbnailSize'],
  'video-encode':['aspectRatio','resolution','fps','range','quality','burnCaptions'],
  'motion-frames':['format','fps','width','height'], 'presenter':['index','displayId'], 'office-reference':[],
});
export const renderIdentifier = value => typeof value==='string' && /^[A-Za-z0-9_-][A-Za-z0-9_.:-]{0,199}$/.test(value);
export const renderGeneration = value => renderIdentifier(value) || Number.isSafeInteger(value) && value>0;
const object = value => value && typeof value==='object' && !Array.isArray(value) && Object.getPrototypeOf(value)===Object.prototype;
function exact(value,keys) {if(!object(value)||Object.keys(value).some(key=>!keys.includes(key)))throw Error('Unknown render fields.');}
export function validateRenderRequest(input) {
  exact(input,['generation','jobId','capability','snapshotGrant','assetGrants','outputGrant','settings']);
  if(!renderGeneration(input.generation)||!['jobId','snapshotGrant','outputGrant'].every(key=>renderIdentifier(input[key]))||!RENDER_CAPABILITIES.includes(input.capability))throw Error('Invalid render identity or capability.');
  if(!Array.isArray(input.assetGrants)||input.assetGrants.length>256||!input.assetGrants.every(renderIdentifier)||new Set(input.assetGrants).size!==input.assetGrants.length)throw Error('Invalid asset grants.');
  const settings=input.settings??{}; exact(settings,fields[input.capability]);
  if(JSON.stringify(settings).length>4096)throw Error('Render settings exceed budget.');
  for(const [key,value] of Object.entries(settings)) {
    if(key==='range'&&input.capability==='video-encode') {exact(value,['start','end']);if(!Number.isSafeInteger(value.start)||!Number.isSafeInteger(value.end)||value.start<0||value.end<=value.start)throw Error('Invalid render range.');}
    else if(['width','height','dpi','bleed','margin','fps','resolution','index','displayId','maxThumbnailSize'].includes(key)) {
      const fractional=['scene-raster','scene-pdf'].includes(input.capability)&&['width','height','dpi','bleed','margin'].includes(key);
      if(!(fractional?Number.isFinite(value):Number.isSafeInteger(value))||value<0||value>(key==='displayId'?Number.MAX_SAFE_INTEGER:100000))throw Error('Invalid render number.');
    }
    else if(['transparent','cropMarks','burnCaptions'].includes(key)) {if(typeof value!=='boolean')throw Error('Invalid render boolean.');}
    else if(key==='quality'&&input.capability!=='video-encode') {if(!Number.isFinite(value)||value<0||value>1)throw Error('Invalid render quality.');}
    else if(typeof value!=='string'||value.length>1000||value.includes('\0'))throw Error('Invalid render setting.');
  }
  if(input.capability==='scene-raster'&&!['png','jpeg','jpg','webp'].includes(settings.format??'png'))throw Error('Invalid raster format.');
  if(input.capability==='motion-frames'&&!['gif','mp4'].includes(settings.format??'mp4'))throw Error('Invalid motion format.');
  if(settings.maxThumbnailSize!==undefined&&(settings.maxThumbnailSize<1||settings.maxThumbnailSize>640))throw Error('Invalid thumbnail bounds.');
  return structuredClone({...input,settings});
}

/** An OS job receipt is separate from exporter success and from a process exit code. */
export function confirmedRenderCleanup(value,request) {
  return value?.confirmed===true && value.ownedJob===true && value.descendants===0 && value.generation===request.generation && value.jobId===request.jobId;
}
