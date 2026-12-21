// Trusted host bootstrap only. This is never populated from page/IPC requests.
// Sealed files remain under the native Rust package guard for the host lifetime.
import {readFile,lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
import {hashWorkRenderFile} from './work-render-file-hash.mjs';
const ROOT=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../..');
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
export const WORK_RENDER_PATHS=Object.freeze({electronPath:'node_modules/electron/dist/electron.exe',helperPath:'native/bin/MuseBenchJob.exe',entryPath:'electron/work-render-fixture-main.mjs'});
export const MEDIA_RENDER_PATHS=Object.freeze({ffmpegPath:'runtime/media/ffmpeg.exe',ffprobePath:'runtime/media/ffprobe.exe'});
const keys=['schemaVersion','mode','appId','fixtureOnly','nodePath','editorBundle',...Object.keys(WORK_RENDER_PATHS),'runtimeHashes'];
function exact(value,fields){return value&&Object.getPrototypeOf(value)===Object.prototype&&Object.keys(value).length===fields.length&&fields.every(k=>Object.hasOwn(value,k));}
async function ordinary(file){let cursor=path.parse(file).root;for(const component of path.relative(cursor,file).split(path.sep)){cursor=path.join(cursor,component);if((await lstat(cursor)).isSymbolicLink())throw Error('Runtime path links are forbidden.');}if(path.resolve(await realpath(file))!==path.resolve(file))throw Error('Runtime path changed.');}
export async function validateWorkRenderRuntimeConfig({root,config,manifest,signal,preferNativePdf=false,includeMedia=true}){
 const media=config&&(Object.hasOwn(config,'ffmpegPath')||Object.hasOwn(config,'ffprobePath'));
 const declared=media?{...WORK_RENDER_PATHS,...MEDIA_RENDER_PATHS}:WORK_RENDER_PATHS;
 if(!path.isAbsolute(root)||!exact(config,[...keys,...(media?Object.keys(MEDIA_RENDER_PATHS):[])])||config.schemaVersion!==1||config.mode!=='sealed'||config.appId!=='local.musebench.rust-pilot'||config.fixtureOnly!==true||config.nodePath!=='runtime/node.exe'||config.editorBundle!=='dist-editor'||!exact(config.runtimeHashes,Object.keys(declared)))throw Error('Invalid sealed runtime configuration.');
 const records=new Map(manifest?.files?.map(record=>[record.path,record]));
 for(const [key,name] of Object.entries(declared)){
  if(config[key]!==name||!/^[a-f0-9]{64}$/.test(config.runtimeHashes[key]))throw Error('Runtime requires fixed paths and hashes.');
  if(records.get(name)?.sha256!==config.runtimeHashes[key])throw Error('Runtime configuration hash differs from sealed manifest.');
 }
 // Each ordinary render session is bound to one format. Only hand out paths
 // and hashes for tools whose files this session actually verifies.
 const paths=includeMedia===false?WORK_RENDER_PATHS:declared;
 for(const name of [...Object.values(paths),config.nodePath,config.editorBundle+'/index.html']){
  const record=records.get(name);if(!record)throw Error('Runtime file missing from sealed manifest.');
  const file=path.join(root,name);await ordinary(file);
  const {bytes,sha256:digest}=await hashWorkRenderFile(file,{signal,maxBytes:record.bytes});
  if(record.bytes!==bytes||record.sha256!==digest)throw Error('Runtime file hash changed.');
 }
 // Host-private preference only; it cannot supply an executable or bypass the sealed manifest.
 let nativePdf;
 if(preferNativePdf===true||process.env.MUSEBENCH_NATIVE_WORK_PDF==='1'){
  try{
   const name='MuseBenchPilot.exe',record=records.get(name),file=path.join(root,name);if(!record)throw Error('Native PDF helper missing from sealed manifest.');
   await ordinary(file);const verified=await hashWorkRenderFile(file,{signal,maxBytes:record.bytes});
   if(verified.bytes!==record.bytes||verified.sha256!==record.sha256)throw Error('Native PDF helper integrity mismatch.');
   nativePdf={executablePath:file,sha256:record.sha256};
  }catch(error){signal?.throwIfAborted();nativePdf=undefined;}
 }
 const runtimeHashes=Object.fromEntries(Object.keys(paths).map(key=>[key,config.runtimeHashes[key]]));
 return {mode:'sealed',...Object.fromEntries(Object.entries(paths).map(([key,name])=>[key,path.join(root,name)])),runtimeHashes,nodePath:path.join(root,config.nodePath),editorBundle:path.join(root,config.editorBundle),nativePdf};
}
/** Missing sealed config cannot fall back if any package manifest is present.
 * Development is explicitly opted in and uses only fixed checkout paths. */
export async function loadWorkRenderRuntimeConfig({allowFixtureDevelopment=false,signal,preferNativePdf=false,includeMedia=true}={}){
 const manifestPath=path.join(ROOT,'manifest.json');let manifest;
 try{await ordinary(manifestPath);manifest=JSON.parse(await readFile(manifestPath,{encoding:'utf8',signal}));if(!manifest||Object.getPrototypeOf(manifest)!==Object.prototype)throw Error('Invalid sealed manifest.');}catch(error){if(error.code!=='ENOENT')throw error;}
 if(manifest){const configPath=path.join(ROOT,'native-runtime.json');await ordinary(configPath);const bytes=await readFile(configPath,{signal});const record=manifest.files?.find(file=>file.path==='native-runtime.json');if(!record||record.sha256!==hash(bytes)||record.bytes!==bytes.length)throw Error('Runtime config is missing from or differs from sealed manifest.');return validateWorkRenderRuntimeConfig({root:ROOT,config:JSON.parse(bytes),manifest,signal,preferNativePdf,includeMedia});}
 if(!allowFixtureDevelopment)throw Error('Sealed runtime package required; development fixture mode must be explicit.');
 const runtimeHashes={},paths={};for(const [key,name]of Object.entries(WORK_RENDER_PATHS)){const file=path.join(ROOT,name);try{await ordinary(file);paths[key]=file;runtimeHashes[key]=(await hashWorkRenderFile(file,{signal})).sha256;}catch(error){if(error.code==='ENOENT'&&['electronPath','helperPath'].includes(key))return {mode:'development-fixture-unavailable',nodePath:path.join(ROOT,'artifacts/rust-migration/runtime-download/node.exe'),editorBundle:path.join(ROOT,'dist-editor')};throw error;}}
 const mediaPaths={},mediaHashes={};for(const [key,name]of Object.entries(includeMedia===false?{}:MEDIA_RENDER_PATHS)){const file=path.join(ROOT,'artifacts/rust-work-render/media-runtime',path.basename(name));try{await ordinary(file);mediaPaths[key]=file;mediaHashes[key]=(await hashWorkRenderFile(file,{signal})).sha256;}catch(error){if(error.code!=='ENOENT')throw error;}}
 if(Object.keys(mediaPaths).length===2){Object.assign(paths,mediaPaths);Object.assign(runtimeHashes,mediaHashes);}
 return {mode:'development-fixture-selfhash',...paths,runtimeHashes,nodePath:path.join(ROOT,'artifacts/rust-migration/runtime-download/node.exe'),editorBundle:path.join(ROOT,'dist-editor')};
}
