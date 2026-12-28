import {createReadStream,lstatSync} from 'node:fs';
// Standalone package validator: copied into the portable package; Node builtins only.
import {lstat,realpath,readdir,readFile} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {pathToFileURL,fileURLToPath} from 'node:url';
import {isDeepStrictEqual} from 'node:util';

// Only independent file reads use this lane. A failure stops new work, and
// every already-started read settles (including its handle cleanup) before throw.
export async function verifyFilesBounded(items,verify){
 let next=0,failure=null;
 async function worker(){
  while(!failure&&next<items.length){
   const index=next++;
   try{await verify(items[index],index);}catch(error){if(!failure||index<failure.index)failure={index,error};}
  }
 }
 await Promise.all(Array.from({length:Math.min(8,items.length)},()=>worker()));
 if(failure)throw failure.error;
}

export const CURRENT_OWNED_BROKER_SOURCE='f82722ac46e83d7d4b41742ff448bed1e173e3ed16208f31468d3f85738ad435';
// Historical sealed packages carry their original source, receipt and binary identities.
const verifiedBrokerSources=new Set([CURRENT_OWNED_BROKER_SOURCE,'63258ac49d9441948b4d651ef2f479ca3d9a9930597cbbf15a2bcc0edca1bc3b']);
export const PACKAGE_PURPOSE='MuseBench disposable Rust migration portable package';
export const GENERATED_BY='scripts/package-rust-pilot.mjs';
export const PINNED_RUNTIME=Object.freeze({
 version:'22.14.0',source:'https://nodejs.org/dist/v22.14.0/',
 archiveSha256:'55b639295920b219bb2acbcfa00f90393a2789095b7323f79475c9f34795f217',
 sha256:'33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b',
 licenseSha256:'1474fea5eff88dc92763acca3ca1f54b51fa153be1529eae74ace35957aea9ce',
 licensePath:'runtime/LICENSE',
});
export const ENTRYPOINTS=Object.freeze({executable:'MuseBenchPilot.exe',runtime:'runtime/node.exe',worker:'src/compat/rust-host.mjs',jobHelper:'native/bin/MuseBenchJob.exe',validator:'scripts/rust-pilot-artifact.mjs'});
export const sha256=value=>createHash('sha256').update(value).digest('hex');
export const INTER_NOTICE_PATH = 'licenses/work-artboards/Inter-OFL-1.1.txt';
const interSource = 'rust/crates/musebench-desktop/src/work_artboard_fonts/';
const interInputs = [
 [interSource+'inter-latin-wght-normal.woff2',48256,'3100e775e8616cd2611beecfa23a4263d7037586789b43f035236a2e6fbd4c62'],
 [interSource+'inter-latin-wght-italic.woff2',51832,'7291b5970da2237441273c03b424a504b70b18f09791473fab99687dcc314720'],
 [interSource+'LICENSE',4477,'3b0a5fca3d17942cde889069889dedbbbd075e9b599968c82a95f4d944e9b345'],
];
export function artboardFontNotice(resources) {
 const inputs = resources.filter(file=>file.path.startsWith(interSource));
 if (!inputs.length) return null;
 if (inputs.length!==interInputs.length || !interInputs.every(([name,bytes,hash])=>inputs.some(file=>file.path===name && file.bytes===bytes && file.sha256===hash))) {
  throw Error('Compiled Work font faces and original OFL text must match the reviewed Inter distribution.');
 }
 return inputs.find(file=>file.path===interSource+'LICENSE');
}
export function safeRelative(name){
 if(typeof name!=='string'||!name||name.length>2048||/[\\:\x00-\x1f\x7f]/.test(name)||name.startsWith('/')||name.split('/').some(part=>!part||part==='.'||part==='..'||/[. ]$/.test(part)||/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(part)))throw Error('Unsafe package path or traversal.');
 return name;
}
export function within(root,file){const relative=path.relative(root,file);return relative===''||(!path.isAbsolute(relative)&&relative!=='..'&&!relative.startsWith('..'+path.sep));}
export async function noLinks(file){
 file=path.resolve(file);let current=path.parse(file).root;
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){
  current=path.join(current,part);
  // Keep the full ancestor walk. Avoid a thread-pool round trip for every
  // path component in this command-line validator (hundreds of thousands).
  try{if(lstatSync(current).isSymbolicLink())throw Error('Package links and junctions are forbidden.');}catch(error){if(error.code!=='ENOENT')throw error;}
 }
}
export async function inventory(directory){
 await noLinks(directory);const files=[];
 async function visit(dir){for(const entry of (await readdir(dir,{withFileTypes:true})).sort((a,b)=>a.name<b.name?-1:a.name>b.name?1:0)){
  const file=path.join(dir,entry.name);await noLinks(file);const stat=await lstat(file);
  if(stat.isDirectory())await visit(file);else if(stat.isFile()){const name=path.relative(directory,file).split(path.sep).join('/');safeRelative(name);files.push(name);}else throw Error('Unsupported package filesystem entry.');
 }}
 await visit(directory);return files.sort();
}
export async function checkDirectories(directory,files){
 const allowed=new Set(['']);for(const file of files){let parent=path.posix.dirname(safeRelative(file.path));while(parent!=='.'){allowed.add(parent);parent=path.posix.dirname(parent);}}
 async function visit(dir){for(const entry of await readdir(dir,{withFileTypes:true})){const file=path.join(dir,entry.name);await noLinks(file);if(entry.isDirectory()){const relative=path.relative(directory,file).split(path.sep).join('/');if(!allowed.has(relative))throw Error('Unexpected unrelated package directory.');await visit(file);}}}
 await visit(directory);
}
// Stable, language-independent digest. Entries sorted lexically by path; UTF-8, LF, no final LF.
export function fingerprint(files){return sha256(files.map(file=>`${file.path}\0${file.bytes}\0${file.sha256}`).join('\n'));}
export async function fileRecord(file,name){
 await noLinks(file);
 const stat=await lstat(file);
 if(!stat.isFile())throw Error(`Required package input is not a file: ${name}`);
 let bytes=0;
 const hash=createHash('sha256');
 if(stat.size<=8*1024*1024){
  const data=await readFile(file);
  hash.update(data);bytes=data.length;
 }else{
  // Independent large binaries can be hashed concurrently without retaining each binary in RAM.
  for await(const chunk of createReadStream(file)){hash.update(chunk);bytes+=chunk.length;}
 }
 await noLinks(file);
 return {path:safeRelative(name),bytes,sha256:hash.digest('hex')};
}
function records(records,label){
 if(!Array.isArray(records)||records.length>50000)throw Error(`Invalid ${label} inventory.`);
 const seen=new Set();let previous='';for(const file of records){safeRelative(file.path);const key=file.path.toLowerCase();if(seen.has(key)||file.path<=previous||!Number.isSafeInteger(file.bytes)||file.bytes<0||!/^([0-9a-f]{64})$/.test(file.sha256))throw Error(`Invalid ${label} path, ordering or digest.`);seen.add(key);previous=file.path;}
}
export const GPUI_SHADER_VENDOR='rust/vendor/gpui-pre-windows-0.3.11';
// All three source collectors must agree on the complete vendored trees.
// Include notices, manifests, attribution and upstream patch provenance.
export function vendoredRustInput(name) {
 return name.startsWith('rust/vendor/gpui-base-0.9.0/') || name.startsWith(GPUI_SHADER_VENDOR+'/') || name.startsWith('rust/vendor/lb-wry-0.53.3/')
  || /^rust\/vendor\/symphonia-(?:codec-vorbis|core|format-mkv|format-ogg)-0\.5\.5\//.test(name)
  || name==='rust/vendor/SYMPHONIA-LICENSE' || name==='rust/vendor/waveform-provenance.json';
}
const gpuiRenderer=GPUI_SHADER_VENDOR+'/src/directx_renderer.rs';
const gpuiBuild=GPUI_SHADER_VENDOR+'/build.rs';
export const GPUI_SHADER_INPUTS=['alpha_correction.hlsl','color_text_raster.hlsl','shaders.hlsl'].map(name=>GPUI_SHADER_VENDOR+'/src/'+name);
// The fixed upstream HLSL closure contains only alpha_correction.hlsl includes.
// Pin both checkout EOL forms so a new external HLSL include cannot escape the
// inventory. Updating shader source requires a separately reviewed closure.
const gpuiShaderHashes=[
 ['d37b106f1266b40a0e17478455dfaac1205214f597e23fbd0a26455c49806bf4','cc6fd00061710fa099d9d3ad867c6a11a29115cd6c531bddebd93eb7cacc42fa'],
 ['53bb7f737dcf5b7c7a2c474cf6e7f649cc4e7d49b5526c2ac5f75f75086ce2b8','b64b101101690fd3b0e7cd31cff3fc3bfc9ba149aeb1ba63ebcec78d6abfff34'],
 ['16045fea900725fcd9cc349266207078c7fe774507d38ed0b5832a320c7c55c5','94076412ecc10e5fddc2f06e7f1c106b30b144566a76bc401f098896488c9485'],
];
export function fixedGpuiShaderGenerator(sources){
 const renderer=sources.find(s=>s.path===gpuiRenderer);if(!renderer)return false;
 const build=sources.find(s=>s.path===gpuiBuild);
 // Exact upstream 0.3.11 sources; only checkout CRLF/LF normalization is allowed.
 if(sha256(renderer.text.replaceAll('\r\n','\n'))!=='cc31db6a7354825e062c4a7a2de12bb31ce3dcbfe34969f18dbd2da1faf078ae'||!build||sha256(build.text.replaceAll('\r\n','\n'))!=='d01829e27c91591c6fc8ee12ea90f279debc7b378c42253739cd94c7eb37a1a4')throw Error('Fixed upstream GPUI shader generator source mismatch.');
 return true;
}
function shaderPath(value){if(typeof value!=='string'||!path.isAbsolute(value))throw Error('Absolute shader provenance path required.');return path.resolve(value).replaceAll('\\','/').replace(/^\/\/\?\//,'').toLowerCase();}
export function selectedGpuiShaderArtifact(text,sourceRoot){
 if(typeof text!=='string'||Buffer.byteLength(text)>8*1024*1024)throw Error('Shader Cargo output budget exceeded.');
 const messages=text.split(/\r?\n/).filter(Boolean).map(line=>JSON.parse(line));if(messages.length>20000)throw Error('Shader Cargo artifact budget exceeded.');
 const selected=messages.filter(m=>m.reason==='compiler-artifact'&&m.target?.name==='gpui_windows'&&m.manifest_path&&shaderPath(m.manifest_path)===shaderPath(path.join(sourceRoot,GPUI_SHADER_VENDOR,'Cargo.toml')));
 if(selected.length!==1)throw Error('Unique selected local GPUI shader Cargo artifact required.');const value=selected[0];
 const id=value.package_id;if(typeof id!=='string'||!id.startsWith('path+file:')||!/#(?:gpui-pre-windows@)?0\.3\.11$/.test(id)||shaderPath(fileURLToPath(id.slice(5).split('#')[0]))!==shaderPath(path.join(sourceRoot,GPUI_SHADER_VENDOR))||shaderPath(value.target.src_path)!==shaderPath(path.join(sourceRoot,GPUI_SHADER_VENDOR,'src/gpui_windows.rs'))||value.profile?.test!==false||value.target.kind?.join(',')!=='lib')throw Error('Local GPUI shader package identity mismatch.');
 const libraries=value.filenames?.filter(f=>{
  const hash=/^libgpui_windows-([0-9a-f]{16})\.rlib$/.exec(path.basename(f))?.[1];
  return hash&&shaderPath(path.dirname(f))===shaderPath(path.join(sourceRoot,'rust/target/release/build/gpui-pre-windows',hash,'out'));
 });
 if(libraries?.length!==1)throw Error('Selected release GPUI shader library required.');
 return {library:libraries[0],depInfo:path.join(path.dirname(libraries[0]),path.basename(libraries[0]).replace(/^lib/,'').replace(/\.rlib$/,'.d'))};
}
export function selectedGpuiFinalExecutable(text,sourceRoot){
 if(typeof text!=='string'||Buffer.byteLength(text)>8*1024*1024)throw Error('Final shader Cargo output budget exceeded.');
 const messages=text.split(/\r?\n/).filter(Boolean).map(line=>JSON.parse(line));if(messages.length>20000)throw Error('Final shader Cargo artifact budget exceeded.');
 const root=path.join(sourceRoot,'rust/crates/musebench-desktop'),exe=path.join(sourceRoot,'rust/target/release/MuseBenchPilot.exe');
 const selected=messages.filter(m=>m.reason==='compiler-artifact'&&m.target?.name==='MuseBenchPilot');
 if(selected.length!==1)throw Error('Unique final shader Cargo bin required.');const value=selected[0],id=value.package_id;
 if(typeof id!=='string'||!id.startsWith('path+file:')||!/#(?:musebench-desktop@)?\d+\.\d+\.\d+$/.test(id)||shaderPath(fileURLToPath(id.slice(5).split('#')[0]))!==shaderPath(root)||shaderPath(value.manifest_path)!==shaderPath(path.join(root,'Cargo.toml'))||shaderPath(value.target.src_path)!==shaderPath(path.join(root,'src/main.rs'))||value.target.kind?.join(',')!=='bin'||value.profile?.test!==false||value.profile?.debug_assertions!==false||shaderPath(value.executable)!==shaderPath(exe)||value.filenames?.filter(f=>shaderPath(f)===shaderPath(exe)).length!==1)throw Error('Final shader Cargo bin identity/path/profile mismatch.');
 return exe;
}
export function shaderDepInfoInputs(text,target){
 if(typeof text!=='string'||Buffer.byteLength(text)>2*1024*1024)throw Error('Shader dep-info budget exceeded.');
 const matches=[];for(const line of text.replace(/\\\r?\n/g,'').split(/\r?\n/)){
  const at=line.indexOf(': ');if(at<0)continue;
  const unescape=s=>s.replace(/\\([ #])/g,'$1');
  if(shaderPath(unescape(line.slice(0,at)))!==shaderPath(target))continue;
  const values=[];let token='';const body=line.slice(at+2);for(let i=0;i<body.length;i++){if(body[i]==='\\'&&[' ','#'].includes(body[i+1])){token+=body[++i];}else if(/\s/.test(body[i])){if(token){values.push(token);token='';}}else token+=body[i];}if(token)values.push(token);matches.push(values);
 }
 if(matches.length!==1)throw Error('Exact shader dep-info target required.');return matches[0];
}
export function selectedGpuiShaderOutput(depText,library,sourceRoot){
 const inputs=shaderDepInfoInputs(depText,library),renderer=path.join(sourceRoot,gpuiRenderer);
 // rustc records local sources relative to Cargo's build cwd. Accept only
 // the exact workspace-relative renderer spelling or its absolute path.
 const relativeRenderer=path.relative(path.join(sourceRoot,'rust'),renderer).split(path.sep).join('/');
 if(!inputs.some(p=>path.isAbsolute(p)?shaderPath(p)===shaderPath(renderer):p.replaceAll('\\','/')===relativeRenderer))throw Error('Shader dep-info does not bind the selected local renderer.');
 const outputs=inputs.filter(p=>/[/\\]out[/\\]shaders_bytes\.rs$/.test(p));
 if(outputs.length!==1||!/^rust\/target\/release\/build\/gpui-pre-windows\/[0-9a-f]{16}\/out\/shaders_bytes\.rs$/.test(path.relative(sourceRoot,outputs[0]).split(path.sep).join('/')))throw Error('Unique local release shader generated output required.');return outputs[0];
}
function validateShaderConstants(text){
 if(typeof text!=='string'||Buffer.byteLength(text)>2*1024*1024)throw Error('Generated shader byte budget exceeded.');
 const names=['QUAD','SHADOW','PATH_RASTERIZATION','PATH_SPRITE','UNDERLINE','MONOCHROME_SPRITE','SUBPIXEL_SPRITE','POLYCHROME_SPRITE','EMOJI_RASTERIZATION'].flatMap(m=>['VERTEX','FRAGMENT'].map(k=>m+'_'+k+'_BYTES')),result=[];
 let rest=text;for(const name of names){
  const match=/^\s*const ([A-Z_]+): &\[u8\] = &\[([\s\d,]+)\];/.exec(rest);if(!match||match[1]!==name)throw Error('Generated shaders must be the fixed pure byte-array constants.');
  const body=match[2].trim().replace(/,$/,'');if(!/^\d+(?:\s*,\s*\d+)*$/.test(body))throw Error('Invalid generated shader bytes.');const numbers=body.split(',').map(Number);
  if(numbers.some(n=>n>255))throw Error('Invalid generated DXBC shader byte constants.');const bytes=Buffer.from(numbers);
  if(bytes.length<36||bytes.toString('ascii',0,4)!=='DXBC'||bytes.readUInt32LE(20)!==1||bytes.readUInt32LE(24)!==bytes.length)throw Error('Invalid generated DXBC shader container.');
  const count=bytes.readUInt32LE(28),end=32+count*4,spans=[];if(count<1||count>64||end>bytes.length)throw Error('Invalid generated DXBC shader chunks.');
  for(let i=0;i<count;i++){const start=bytes.readUInt32LE(32+i*4);if(start<end||start+8>bytes.length)throw Error('Invalid generated DXBC shader chunk offset.');const finish=start+8+bytes.readUInt32LE(start+4);if(finish>bytes.length||spans.some(s=>start<s.end&&finish>s.start))throw Error('Invalid generated DXBC shader chunk range.');spans.push({start,end:finish});}
  result.push({name,bytes});rest=rest.slice(match[0].length);
 }
 if(rest.trim())throw Error('Unexpected generated shader Rust code.');return result;
}
const MAX_SHADER_EXE=256*1024*1024;
function shaderPeSections(exe){
 if(!Buffer.isBuffer(exe)||exe.length<256||exe.length>MAX_SHADER_EXE||exe.toString('ascii',0,2)!=='MZ')throw Error('Invalid shader final executable PE.');
 const pe=exe.readUInt32LE(60);if(pe+24>exe.length||exe.toString('binary',pe,pe+4)!=='PE\0\0'||exe.readUInt16LE(pe+4)!==0x8664)throw Error('Invalid shader final executable PE header.');
 const count=exe.readUInt16LE(pe+6),optional=exe.readUInt16LE(pe+20),table=pe+24+optional;
 if(count<1||count>96||optional<112||table+40*count>exe.length||exe.readUInt16LE(pe+24)!==0x20b)throw Error('Invalid shader final executable sections.');
 const result=[];for(let i=0;i<count;i++){const at=table+40*i,bytes=exe.readUInt32LE(at+16),offset=exe.readUInt32LE(at+20),flags=exe.readUInt32LE(at+36);if(offset+bytes>exe.length)throw Error('Invalid shader executable section bounds.');if(bytes&&offset<table+40*count)throw Error('Shader executable section overlaps headers.');if((flags&0x40000040)===0x40000040&&!(flags&0x22000000))result.push({index:i,offset,bytes});}
 return result;
}
export function locateGpuiShaderBuffers(text,exe){
 const sections=shaderPeSections(exe),ranges=[];
 for(const {name,bytes}of validateShaderConstants(text)){
  let found=null;for(const section of sections){const data=exe.subarray(section.offset,section.offset+section.bytes),at=data.indexOf(bytes);if(at>=0){found={name,offset:section.offset+at,bytes:bytes.length,sha256:sha256(bytes),section:section.index};break;}}
  if(!found)throw Error('Generated shader buffer missing from final executable initialized data: '+name);ranges.push(found);
 }
 return {scope:'exact-dxbc-buffers-in-final-pe-initialized-data',ranges};
}
function validateShaderLinkage(g){
 if(g.executable?.path!=='rust/target/release/MuseBenchPilot.exe'||g.executable.bytes<=0||g.executable.bytes>MAX_SHADER_EXE||g.linkage?.scope!=='exact-dxbc-buffers-in-final-pe-initialized-data'||g.linkage.ranges?.length!==18)throw Error('Missing shader final executable linkage.');
 const buffers=validateShaderConstants(g.output.text);for(let i=0;i<buffers.length;i++){const b=buffers[i],r=g.linkage.ranges[i];if(r.name!==b.name||r.bytes!==b.bytes.length||r.sha256!==sha256(b.bytes)||!Number.isSafeInteger(r.offset)||r.offset<0||r.offset+r.bytes>g.executable.bytes||!Number.isInteger(r.section)||r.section<0||r.section>=96)throw Error('Invalid shader executable buffer range/hash.');}return buffers;
}
export function verifyGpuiShaderExecutable(g,exe){
 const buffers=validateShaderLinkage(g);if(exe.length!==g.executable.bytes||sha256(exe)!==g.executable.sha256)throw Error('Shader final executable bytes/hash mismatch.');const sections=shaderPeSections(exe);
 for(let i=0;i<buffers.length;i++){const r=g.linkage.ranges[i],section=sections.find(s=>s.index===r.section);if(!section||r.offset<section.offset||r.offset+r.bytes>section.offset+section.bytes||!exe.subarray(r.offset,r.offset+r.bytes).equals(buffers[i].bytes))throw Error('Shader executable buffer range mismatch.');}return true;
}
export function validateGpuiShaderOutput(generated,sourceRecords){
 if(generated?.schemaVersion!==2||generated.scope!=='local-gpui-0.3.11-release-shaders-final-exe')throw Error('Missing generated shader provenance.');
 const g=generated,source=new Map(sourceRecords.map(f=>[f.path,f]));records(g.records,'generated shader');
 for(const name of ['cargoOutput','depInfo','finalDepInfo','output']){const item=g[name];if(!item||typeof item.text!=='string'||item.record?.bytes!==Buffer.byteLength(item.text)||item.record.sha256!==sha256(item.text)||!isDeepStrictEqual(item.record,source.get(item.record.path)))throw Error('Generated shader text/record provenance mismatch.');}
 const expected=[g.cargoOutput.record,g.depInfo.record,g.finalDepInfo.record,g.output.record,g.library,g.executable].sort((a,b)=>a.path<b.path?-1:a.path>b.path?1:0);
 if(!isDeepStrictEqual(g.records,expected)||g.records.some(r=>!isDeepStrictEqual(source.get(r.path),r)))throw Error('Generated shader file record provenance mismatch.');
 const selected=selectedGpuiShaderArtifact(g.cargoOutput.text,g.sourceRoot),absolute=r=>path.join(g.sourceRoot,r.path);
 if(shaderPath(selected.library)!==shaderPath(absolute(g.library))||shaderPath(selected.depInfo)!==shaderPath(absolute(g.depInfo.record))||g.library.bytes<=0||g.finalDepInfo.record.path!=='rust/target/release/MuseBenchPilot.d')throw Error('Selected shader artifact/dep-info record mismatch.');
 const output=selectedGpuiShaderOutput(g.depInfo.text,selected.library,g.sourceRoot);
 if(shaderPath(output)!==shaderPath(absolute(g.output.record)))throw Error('Generated shader output record mismatch.');
 const finalExecutable=selectedGpuiFinalExecutable(g.cargoOutput.text,g.sourceRoot);
 if(shaderPath(finalExecutable)!==shaderPath(absolute(g.executable)))throw Error('Final shader executable record mismatch.');
 // Cargo's final .d describes application inputs, not transitive generated
 // constants. Keep that real observation, but use executable bytes for linkage.
 const final=shaderDepInfoInputs(g.finalDepInfo.text,finalExecutable),main=path.join(g.sourceRoot,'rust/crates/musebench-desktop/src/main.rs');
 if(!final.some(p=>path.isAbsolute(p)?shaderPath(p)===shaderPath(main):p.replaceAll('\\','/')==='crates/musebench-desktop/src/main.rs'))throw Error('Final shader dep-info omits application main source.');
 validateShaderLinkage(g);return g;
}

// Minimal Rust token walk for literal include macros. Comments (including
// nested block comments), ordinary strings and raw strings cannot inject refs.
// Unresolved macros reject; this does not evaluate Rust or guess cfg branches.
// Count every Rust configuration, including the vendored GPUI sources and fixtures.
export const COMPILED_SOURCE_TOTAL_LIMIT=40*1024*1024, COMPILED_SOURCE_FILE_LIMIT=16*1024*1024;
export function compiledResourceReferences(sources){
 if(!Array.isArray(sources)||sources.length>50000||sources.some(item=>typeof item.text!=='string'||Buffer.byteLength(item.text)>COMPILED_SOURCE_FILE_LIMIT)||sources.reduce((total,item)=>total+Buffer.byteLength(item.text),0)>COMPILED_SOURCE_TOTAL_LIMIT)throw Error('Compiled resource source budget exceeded.');
 const gpui=fixedGpuiShaderGenerator(sources);
 const references=new Set(gpui?GPUI_SHADER_INPUTS:[]),sourcePaths=new Set(sources.map(source=>source.path));
 for(const source of sources){
  safeRelative(source.path);const text=gpui&&source.path===gpuiRenderer?source.text.replace('include!(concat!(env!("OUT_DIR"), "/shaders_bytes.rs"));',''):source.text,tokens=[];let i=0;
  while(i<text.length){
   if(tokens.length>1000000)throw Error('Compiled resource token budget exceeded.');
   if(/\s/.test(text[i])){i++;continue;}
   if(text.startsWith('//',i)){const end=text.indexOf('\n',i);i=end<0?text.length:end+1;continue;}
   if(text.startsWith('/*',i)){let depth=1;i+=2;while(i<text.length&&depth){if(text.startsWith('/*',i)){depth++;i+=2;}else if(text.startsWith('*/',i)){depth--;i+=2;}else i++;}if(depth)throw Error('Invalid compiled resource Rust comment.');continue;}
   const raw=/^(?:br|r)(#*)"/.exec(text.slice(i));
   if(raw){const end=text.indexOf('"'+raw[1],i+raw[0].length);if(end<0)throw Error('Invalid compiled resource Rust raw string.');tokens.push({kind:'string',value:text.slice(i+raw[0].length,end)});i=end+1+raw[1].length;continue;}
   if(text[i]==='"'){
    const start=i++;while(i<text.length){if(text[i]==='\\'){i+=2;continue;}if(text[i++]==='"')break;}
    tokens.push({kind:'string',literal:text.slice(start,i)});continue;
   }
   // A Rust char cannot contain an identifier; leave lifetime identifiers alone.
   if(text[i]==="'"){const char=/^'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\r\n])'/u.exec(text.slice(i));if(char){i+=char[0].length;continue;}}
   const identifier=/^[A-Za-z_][A-Za-z0-9_]*/.exec(text.slice(i));if(identifier){tokens.push({kind:'identifier',value:identifier[0]});i+=identifier[0].length;continue;}
   tokens.push({kind:'punctuation',value:text[i++]});
  }
  for(let index=0;index<tokens.length;index++){
   const token=tokens[index];if(token.kind!=='identifier'||!['include_str','include_bytes','include'].includes(token.value)||tokens[index+1]?.value!=='!')continue;
   const arg=tokens[index+3];let end=index+4;if(tokens[end]?.value===',')end++;
   if(tokens[index+2]?.value!=='('||arg?.kind!=='string'||tokens[end]?.value!==')')throw Error('Only literal Rust include macros are supported for compiled resources.');
   let name;try{name=arg.literal===undefined?arg.value:JSON.parse(arg.literal);}catch{throw Error('Invalid literal Rust include path.');}
   if(typeof name!=='string'||!name||/[\\:\x00-\x1f\x7f]/.test(name)||name.startsWith('/'))throw Error('Invalid compiled resource include path.');
   const resolved=path.posix.normalize(path.posix.join(path.posix.dirname(source.path),name));safeRelative(resolved);
   if(token.value==='include'&&(!resolved.endsWith('.rs')||!sourcePaths.has(resolved)))throw Error('Literal include! requires an inventoried Rust source.');
   references.add(resolved);
   if(references.size>50000)throw Error('Compiled resource membership budget exceeded.');
  }
 }
 return [...references].sort();
}
export function validateCompiledResourceInputs(proof,sourceRecords){
 if(!((proof?.schemaVersion===1&&proof.scope==='rust-literal-includes-all-configurations')||(proof?.schemaVersion===2&&proof.scope==='rust-includes-fixed-gpui-shaders'))||!Array.isArray(proof.sources)||proof.sources.length>50000)throw Error('Missing or invalid compiled resource proof.');
 records(proof.files,'compiled resource');if(proof.files.reduce((total,file)=>total+file.bytes,0)>128*1024*1024)throw Error('Compiled resource byte budget exceeded.');const source=new Map(sourceRecords.map(file=>[file.path,file]));
 const expected=[...source.keys()].filter(name=>name.startsWith('rust/')&&!name.startsWith('rust/target/')&&name.endsWith('.rs')).sort();
 if(!isDeepStrictEqual(proof.sources.map(item=>item.path),expected))throw Error('Compiled resource Rust source membership mismatch.');
 let total=0;for(const item of proof.sources){safeRelative(item.path);if(typeof item.text!=='string')throw Error('Compiled resource source budget exceeded.');const size=Buffer.byteLength(item.text);if(size>COMPILED_SOURCE_FILE_LIMIT||(total+=size)>COMPILED_SOURCE_TOTAL_LIMIT)throw Error('Compiled resource source budget exceeded.');const record=source.get(item.path);if(record.bytes!==size||record.sha256!==sha256(item.text))throw Error('Compiled resource source bytes/hash mismatch.');}
 if(fixedGpuiShaderGenerator(proof.sources)!==(proof.schemaVersion===2))throw Error('Generated shader resource schema mismatch.');
 if(proof.schemaVersion===2)for(const [index,name]of GPUI_SHADER_INPUTS.entries())if(!gpuiShaderHashes[index].includes(source.get(name)?.sha256))throw Error('Fixed upstream shader HLSL input mismatch.');
 if(!isDeepStrictEqual(compiledResourceReferences(proof.sources),proof.files.map(file=>file.path)))throw Error('Compiled resource include inventory mismatch.');
 for(const file of proof.files){const original=source.get(file.path);if(!original||original.sha256!==file.sha256||original.bytes!==file.bytes)throw Error('Compiled resource provenance mismatch.');}
 return proof;
}
export function validateCompiledResources(proof,sourceRecords){validateCompiledResourceInputs(proof,sourceRecords);if(proof.schemaVersion===2)validateGpuiShaderOutput(proof.generated,sourceRecords);return proof;}
export function validateManifest(manifest,{allowLegacyBuildIdentity=false}={}){
 if(manifest.schemaVersion!==1||manifest.purpose!==PACKAGE_PURPOSE||manifest.generatedBy!==GENERATED_BY||!['preliminary','candidate'].includes(manifest.status))throw Error('Not an owned generated pilot package.');
 for(const [key,value]of Object.entries(ENTRYPOINTS))if(manifest.entrypoints?.[key]!==value)throw Error('Package entrypoint mismatch.');
 for(const [key,value]of Object.entries(PINNED_RUNTIME))if(manifest.runtime?.[key]!==value)throw Error('Exact Node runtime identity mismatch.');
 records(manifest.files,'artifact');records(manifest.source?.files,'source');records(manifest.dependencies?.files,'dependency');
 if(fingerprint(manifest.files)!==manifest.artifactFingerprint||fingerprint(manifest.source.files)!==manifest.source.fingerprint||fingerprint(manifest.dependencies.files)!==manifest.dependencies.fingerprint)throw Error('Package inventory fingerprint mismatch.');
 if(manifest.ownedMeasurementBroker!==undefined){const b=manifest.ownedMeasurementBroker;if(!b||Object.keys(b).sort().join(',')!=='exeSha256,kind,receiptSha256,sourceSha256'||b.kind!=='owned-measurement-broker-v1'||!verifiedBrokerSources.has(b.sourceSha256)||![b.exeSha256,b.receiptSha256].every(x=>/^[0-9a-f]{64}$/.test(x)))throw Error('Invalid owned measurement broker marker.');}
 if(manifest.ownedSpeechHelper!==undefined){const b=manifest.ownedSpeechHelper;if(!b||Object.keys(b).sort().join(',')!=='assemblySha256,compilerSha256,exeSha256,kind,receiptSha256,sourceSha256'||b.kind!=='owned-speech-helper-v1'||b.exeSha256!=='ac0df9d1b9279a5d1de368c982a9feb966a96614bdfd11dcb01a6131e84ec903'||b.receiptSha256!=='3d881c576c512b00f3a3e93473997859039686d839afa59954e93870c0040eac'||b.sourceSha256!=='8194c07da59c2614dbf4cbdab603b6c13e8555f74b5eba41cc2ebf797074b8b9'||b.compilerSha256!=='eca02e6b15cde93009a59a3d129d5a77fb5008f2e1cf62cf573b6737c747ecc3'||b.assemblySha256!=='a5824a64a0e976fe257503c9c603e2bb04db47e42f99c2ea4ad8f44e3daefe38'||![b.exeSha256,b.receiptSha256].every(x=>/^[0-9a-f]{64}$/.test(x)))throw Error('Invalid owned speech helper marker.');}
 if(manifest.status==='candidate'&&manifest.source.rustBuildMatches!==true)throw Error('Candidate Rust build receipt mismatch.');
 safeRelative(manifest.source.buildReceipt);
 if((manifest.buildIdentity||!allowLegacyBuildIdentity)&&(manifest.buildIdentity?.receiptPath!=='provenance/rust-build.json'||!/^[0-9a-f]{64}$/.test(manifest.buildIdentity?.receiptSha256)))throw Error('Package build receipt provenance identity mismatch.');
 return manifest;
}
export async function validatePilotPackage({directory,expectedManifestSha256}={}){
 if(typeof directory!=='string'||!path.isAbsolute(directory))throw Error('Absolute package directory required.');
 directory=path.resolve(directory);await noLinks(directory);if(await realpath(directory)!==directory)throw Error('Canonical package directory required.');
 const manifestFile=path.join(directory,'manifest.json');await noLinks(manifestFile);const bytes=await readFile(manifestFile);if(bytes.length>16*1024*1024)throw Error('Package manifest is too large.');
 if(expectedManifestSha256&&sha256(bytes)!==expectedManifestSha256)throw Error('Package manifest hash identity mismatch.');
 const manifest=validateManifest(JSON.parse(bytes));
 const actual=(await inventory(directory)).filter(name=>name!=='manifest.json');
 await checkDirectories(directory,manifest.files);
 if(actual.length!==manifest.files.length||actual.some((name,index)=>manifest.files[index].path!==name))throw Error('Missing or unexpected package inventory files.');
 await verifyFilesBounded(manifest.files,async file=>{const checked=await fileRecord(path.join(directory,file.path),file.path);if(file.bytes!==checked.bytes||file.sha256!==checked.sha256)throw Error(`Package size/hash mismatch: ${file.path}`);});
 const lookup=new Map(manifest.files.map(file=>[file.path,file]));
 for(const file of [...Object.values(ENTRYPOINTS),'runtime/LICENSE','native/bin/MuseBenchJob.build.json','LICENSE','LICENSE-SCOPE.md','package.json','provenance/rust-build.json','licenses/cargo/manifest.json'])if(!lookup.has(file))throw Error(`Missing required package asset: ${file}`);
 if(!manifest.files.some(file=>file.path.startsWith('templates/tea-store/')))throw Error('Missing required package templates.');
 if(lookup.get(ENTRYPOINTS.runtime).sha256!==PINNED_RUNTIME.sha256||lookup.get('runtime/LICENSE').sha256!==PINNED_RUNTIME.licenseSha256)throw Error('Exact Node runtime hash mismatch.');
 const helper=JSON.parse(await readFile(path.join(directory,'native/bin/MuseBenchJob.build.json'),'utf8'));
 if(helper.schemaVersion!==1||helper.exeSha256!==lookup.get(ENTRYPOINTS.jobHelper).sha256)throw Error('Native helper build receipt mismatch.');
 if(manifest.ownedMeasurementBroker){const b=manifest.ownedMeasurementBroker,source=new Map(manifest.source.files.map(file=>[file.path,file]));if(helper.purpose!=='current-owned-broker-fixture'||helper.source!=='native/windows-job.cs'||helper.sourceSha256!==b.sourceSha256||helper.exeSha256!==b.exeSha256||lookup.get(ENTRYPOINTS.jobHelper).sha256!==b.exeSha256||lookup.get('native/bin/MuseBenchJob.build.json').sha256!==b.receiptSha256||source.get('native/windows-job-owned-broker.cs')?.sha256!==b.sourceSha256||!/[\\/]Microsoft\.NET[\\/]Framework64[\\/]v4\.0\.30319[\\/]csc\.exe$/i.test(helper.compiler?.path??'')||!/^[0-9a-f]{64}$/.test(helper.compiler?.sha256??''))throw Error('Owned measurement broker proof mismatch.');}
 if(manifest.ownedSpeechHelper){const b=manifest.ownedSpeechHelper,source=new Map(manifest.source.files.map(file=>[file.path,file])),speech=lookup.get('native/bin/MuseBenchSpeech.exe'),receipt=lookup.get('native/bin/MuseBenchSpeech.build.json');if(!speech||!receipt||speech.sha256!==b.exeSha256||receipt.sha256!==b.receiptSha256||source.get('native/windows-speech.cs')?.sha256!==b.sourceSha256)throw Error('Speech helper inventory mismatch.');const value=JSON.parse(await readFile(path.join(directory,'native/bin/MuseBenchSpeech.build.json'),'utf8'));if(value.schemaVersion!==1||value.purpose!=='current-owned-speech-fixture'||value.source!=='native/windows-speech.cs'||value.sourceSha256!==b.sourceSha256||value.exeSha256!==b.exeSha256||value.compiler?.sha256!==b.compilerSha256||value.assembly?.sha256!==b.assemblySha256)throw Error('Speech helper receipt mismatch.');}
 const bundledReceipt=lookup.get(manifest.buildIdentity.receiptPath),source=new Map(manifest.source.files.map(file=>[file.path,file])),originalReceipt=source.get(manifest.source.buildReceipt);
 if(bundledReceipt.sha256!==manifest.buildIdentity.receiptSha256)throw Error('Package build receipt hash mismatch.');
 if(!originalReceipt||originalReceipt.sha256!==bundledReceipt.sha256||originalReceipt.bytes!==bundledReceipt.bytes)throw Error('Package source build receipt bytes/hash mismatch.');
 const receiptBytes=await readFile(path.join(directory,manifest.buildIdentity.receiptPath));if(receiptBytes.length>48*1024*1024)throw Error('Rust build receipt size exceeds budget.');const receipt=JSON.parse(receiptBytes);
 if(receipt.schemaVersion!==1||!Array.isArray(receipt.files)||!receipt.files.length||receipt.files.length>50000||receipt.executable?.path!=='rust/target/release/MuseBenchPilot.exe')throw Error('Invalid packaged Rust build receipt.');
 const buildFiles=new Map();for(const file of receipt.files){safeRelative(file.path);const name='rust/'+file.path;if(buildFiles.has(name)||!/^[0-9a-f]{64}$/.test(file.sha256))throw Error('Invalid packaged Rust build receipt source path.');buildFiles.set(name,file.sha256);}
 if(lookup.has('native-runtime.json')||receipt.compiledResources){
  validateCompiledResources(receipt.compiledResources,manifest.source.files);
  const fontNotice=artboardFontNotice(receipt.compiledResources.files);
  if(fontNotice && !isDeepStrictEqual(lookup.get(INTER_NOTICE_PATH),{...fontNotice,path:INTER_NOTICE_PATH})){
   throw Error('Missing original Inter font license in the portable package.');
  }
  if(receipt.compiledResources.schemaVersion===2&&(!isDeepStrictEqual(receipt.compiledResources.generated.cargoOutput.record,receipt.build?.logs?.stdout)||receipt.build?.exitCode!==0||!receipt.build?.command?.includes('--message-format=json-render-diagnostics')))throw Error('Generated shader proof is not bound to this successful Cargo build stdout.');
  for(const item of receipt.compiledResources.sources)if(buildFiles.get(item.path)!==sha256(item.text))throw Error('Compiled resource receipt source binding mismatch.');
  if(receipt.compiledResources.schemaVersion===2){const g=receipt.compiledResources.generated,exe=lookup.get(ENTRYPOINTS.executable);if(!isDeepStrictEqual(g.executable,receipt.executable)||g.executable.bytes!==exe.bytes||g.executable.sha256!==exe.sha256)throw Error('Shader final executable is not this packaged build.');verifyGpuiShaderExecutable(g,await readFile(path.join(directory,ENTRYPOINTS.executable)));}
 }
 const licenses=manifest.licenses,corpus=JSON.parse(await readFile(path.join(directory,'licenses/cargo/manifest.json'),'utf8')),dependencies=new Map(manifest.dependencies.files.map(file=>[file.path,file])),lock=dependencies.get('rust/Cargo.lock'),sourceLock=source.get('rust/Cargo.lock');
 if(!licenses||licenses.schemaVersion!==1||licenses.scope!=='all-target-resolved-metadata'||!isDeepStrictEqual(licenses,corpus)||!lock||!sourceLock||licenses.lockSha256!==lock.sha256||sourceLock.sha256!==lock.sha256||sourceLock.bytes!==lock.bytes||!/^[0-9a-f]{64}$/.test(licenses.metadataSha256)||!['fresh-locked-offline-cargo','validated-build-receipt'].includes(licenses.resolutionAuthority))throw Error('Cargo license/dependency proof records disagree.');
 if(licenses.resolutionAuthority==='validated-build-receipt'){
  const proof=receipt.cargoResolution,metadata=licenses.metadataSource;safeRelative(metadata?.path);const original=source.get(metadata.path);
  if(proof?.schemaVersion!==1||proof.scope!=='cargo-metadata-locked-all-targets'||proof.lockSha256!==lock.sha256||proof.lockSha256!==licenses.lockSha256||proof.metadataSha256!==licenses.metadataSha256||metadata.sha256!==proof.metadataSha256||!original||original.sha256!==metadata.sha256||original.bytes!==metadata.bytes)throw Error('Cargo supplied resolution proof mismatch.');
 }
 if(manifest.status==='candidate'||manifest.source.rustBuildMatches===true){
  const executable=lookup.get(ENTRYPOINTS.executable);if(receipt.sourceInputsStable!==true||receipt.executable.sha256!==executable.sha256||receipt.executable.bytes!==executable.bytes)throw Error('Package build receipt executable provenance mismatch.');
  for(const [name,digest]of buildFiles)if(source.get(name)?.sha256!==digest)throw Error('Package build receipt source provenance mismatch.');
  for(const [name]of source)if(name.startsWith('rust/')&&!name.startsWith('rust/target/')&&(/\.(rs|toml)$/.test(name)||name==='rust/Cargo.lock')&&!buildFiles.has(name))throw Error('Package build receipt source inventory mismatch.');
 }
 return manifest;
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href){
 const args=process.argv.slice(2);
 if(args.length!==2||args[0]!=='--directory'){process.stderr.write('Usage: node rust-pilot-artifact.mjs --directory <absolute package directory>\n');process.exitCode=1;}
 else try{const m=await validatePilotPackage({directory:args[1]});process.stdout.write(JSON.stringify({schemaVersion:m.schemaVersion,status:m.status,artifactFingerprint:m.artifactFingerprint})+'\n');}catch(error){process.stderr.write(`Pilot package validation rejected: ${error.message}\n`);process.exitCode=1;}
}
