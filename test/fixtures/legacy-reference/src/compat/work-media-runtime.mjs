import {hashWorkRenderFile} from './work-render-file-hash.mjs';
import {lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {discoverWorkMediaCapabilities,runMediaProcess} from '../../electron/work-media-worker.mjs';

// Pure source-pipeline requirement check; this does not grant executable trust.
// Only qualifyWorkMediaRuntime binds this check to verified tools below.
export function validateWorkMediaSourceCapabilities(capabilities){
 const common=['scale','format','fps','trim','setpts','overlay','color'];
 const video=[...common,'setsar','atrim','asetpts','amix','apad','adelay','volume','aresample','atempo','afade','fade','crop','pad','rotate'];
 const gif=['scale','split','palettegen','paletteuse'];
 if(!capabilities.mp4||!capabilities.gif||!video.every(name=>capabilities.filters.includes(name))||!gif.every(name=>capabilities.filters.includes(name)))throw Error('Sealed media runtime is missing required source encoders or filters.');
}

// Trusted host construction only. A page never supplies this descriptor or an
// executable argument. Both binaries are pinned before any process is started.
export async function qualifyWorkMediaRuntime(binding,{signal}={}){
 if(binding===undefined||binding===null)return null;
 const keys=['ffmpegPath','ffprobePath'];
 if(!binding||Object.getPrototypeOf(binding)!==Object.prototype||Object.keys(binding).some(key=>![...keys,'runtimeHashes'].includes(key))||keys.some(key=>typeof binding[key]!=='string'||!path.isAbsolute(binding[key])||binding[key].includes('\0')||!/^[a-f0-9]{64}$/.test(binding.runtimeHashes?.[key]??'')))throw Error('Complete sealed media runtime binding required.');
 for(const key of keys){
  signal?.throwIfAborted();
  const file=path.resolve(binding[key]);let cursor=path.parse(file).root;
  for(const part of path.relative(cursor,file).split(path.sep)){cursor=path.join(cursor,part);if((await lstat(cursor)).isSymbolicLink())throw Error('Media runtime integrity path mismatch.');}
  const info=await lstat(file);
  if(!info.isFile()||info.size>512*1024**2||path.resolve(await realpath(file))!==file||(await hashWorkRenderFile(file,{signal,maxBytes:512*1024**2})).sha256!==binding.runtimeHashes[key])throw Error('Media runtime integrity mismatch.');
 }
 const capabilities=await discoverWorkMediaCapabilities({ffmpegPath:binding.ffmpegPath,ffprobePath:binding.ffprobePath,signal});
 if(!capabilities.available)throw Error('Sealed media tool roles could not be verified.');
 const probeVersion=(await runMediaProcess(binding.ffprobePath,['-version'],{signal,timeoutMs:5000,maxOutputBytes:65536})).stdout.split(/\r?\n/,1)[0];
 const version=capabilities.toolVersion?.match(/^ffmpeg version (\S+)/)?.[1];
 if(!version||probeVersion.match(/^ffprobe version (\S+)/)?.[1]!==version)throw Error('Sealed media tool versions differ.');
 signal?.throwIfAborted();validateWorkMediaSourceCapabilities(capabilities);
 return Object.freeze({...capabilities,probeVersion,runtimeHashes:Object.freeze(Object.fromEntries(keys.map(key=>[key,binding.runtimeHashes[key]])))});
}
