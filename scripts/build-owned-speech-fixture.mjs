// Explicit disposable fixed-source speech helper fixture; no device access.
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {readFile,writeFile,mkdir,mkdtemp,realpath,copyFile,lstat} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {noLinks} from './rust-pilot-artifact.mjs';
const run=promisify(execFile),root=path.resolve(fileURLToPath(new URL('../',import.meta.url))),parent=path.join(root,'artifacts/rust-migration-continuation');
const source=path.join(root,'native/windows-speech.cs'),sourceSha='8194c07da59c2614dbf4cbdab603b6c13e8555f74b5eba41cc2ebf797074b8b9',compilerSha='eca02e6b15cde93009a59a3d129d5a77fb5008f2e1cf62cf573b6737c747ecc3',assemblySha='a5824a64a0e976fe257503c9c603e2bb04db47e42f99c2ea4ad8f44e3daefe38';
const digest=bytes=>createHash('sha256').update(bytes).digest('hex'),hash=async file=>digest(await readFile(file));
async function inputs(){const base=process.env.SystemRoot??'C:\\Windows',compiler=await realpath(path.join(base,'Microsoft.NET/Framework64/v4.0.30319/csc.exe')),assembly=await realpath(path.join(base,'Microsoft.NET/assembly/GAC_MSIL/System.Speech/v4.0_4.0.0.0__31bf3856ad364e35/System.Speech.dll'));for(const file of [source,compiler,assembly])await noLinks(file);if(await hash(source)!==sourceSha||await hash(compiler)!==compilerSha||await hash(assembly)!==assemblySha)throw Error('Fixed speech source/compiler/assembly mismatch.');return{compiler,assembly};}
export async function buildOwnedSpeechFixture(){if(process.platform!=='win32')throw Error('Windows speech fixture compiler required.');const {compiler,assembly}=await inputs();await noLinks(parent);await mkdir(parent,{recursive:true});const directory=await mkdtemp(path.join(parent,'owned-speech-')),snapshot=path.join(directory,'windows-speech.cs'),executable=path.join(directory,'MuseBenchSpeech.exe');await writeFile(snapshot,await readFile(source),{flag:'wx'});await run(compiler,['/nologo','/target:exe','/platform:anycpu',`/out:${executable}`,`/reference:${assembly}`,'/reference:System.Web.Extensions.dll',snapshot],{windowsHide:true,shell:false,timeout:30000,maxBuffer:65536});await inputs();if(await hash(snapshot)!==sourceSha)throw Error('Speech source changed during build.');const receipt={schemaVersion:1,purpose:'current-owned-speech-fixture',directory,source:'native/windows-speech.cs',sourceSha256:sourceSha,snapshot,executable,exeSha256:await hash(executable),compiler:{path:compiler,sha256:compilerSha},assembly:{path:assembly,sha256:assemblySha}};await writeFile(path.join(directory,'build.json'),JSON.stringify(receipt,null,2)+'\n',{flag:'wx'});return receipt;}
const receiptSha='3d881c576c512b00f3a3e93473997859039686d839afa59954e93870c0040eac';
const exeSha='ac0df9d1b9279a5d1de368c982a9feb966a96614bdfd11dcb01a6131e84ec903';
const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
async function regular(file,maxBytes){
 await noLinks(file);const info=await lstat(file);
 if(!info.isFile()||info.nlink!==1||info.size>maxBytes||await realpath(file)!==file)throw Error('Noncanonical speech fixture file.');
 return readFile(file);
}
async function fixedReceipt(receiptFile){
 const bytes=await regular(receiptFile,65536);
 if(digest(bytes)!==receiptSha)throw Error('Unknown speech build provenance.');
 const receipt=JSON.parse(bytes),{compiler,assembly}=await inputs();
 if(receipt.schemaVersion!==1||receipt.purpose!=='current-owned-speech-fixture'||receipt.source!=='native/windows-speech.cs'||receipt.sourceSha256!==sourceSha||receipt.exeSha256!==exeSha||receipt.compiler?.path!==compiler||receipt.compiler?.sha256!==compilerSha||receipt.assembly?.path!==assembly||receipt.assembly?.sha256!==assemblySha)throw Error('Invalid fixed speech fixture receipt.');
 return {bytes,receipt};
}
async function fixedCopies(directory){
 await noLinks(directory);
 if(await realpath(directory)!==directory)throw Error('Noncanonical speech fixture directory.');
 const snapshot=path.join(directory,'windows-speech.cs'),executable=path.join(directory,'MuseBenchSpeech.exe');
 if(digest(await regular(snapshot,1024*1024))!==sourceSha||digest(await regular(executable,16*1024*1024))!==exeSha)throw Error('Speech fixture evidence changed.');
 return {snapshot,executable};
}
function localDirectory(receiptFile){
 if(typeof receiptFile!=='string'||!path.isAbsolute(receiptFile)||path.resolve(receiptFile)!==receiptFile||path.basename(receiptFile)!=='build.json')throw Error('Exact speech receipt path required.');
 const directory=path.dirname(receiptFile);
 if(path.dirname(directory)!==parent||!/^owned-speech-[A-Za-z0-9]+$/.test(path.basename(directory)))throw Error('Speech receipt is outside this checkout.');
 return directory;
}
// Reuse only the already pinned executable/build record. The original build.json
// stays byte-identical; the separate local binding makes no new compiler claim.
export async function rebindOwnedSpeechFixture(originalReceiptFile){
 originalReceiptFile=path.resolve(originalReceiptFile);
 const {bytes,receipt}=await fixedReceipt(originalReceiptFile);
 if(originalReceiptFile!==path.join(receipt.directory,'build.json')||receipt.snapshot!==path.join(receipt.directory,'windows-speech.cs')||receipt.executable!==path.join(receipt.directory,'MuseBenchSpeech.exe'))throw Error('Original speech provenance path mismatch.');
 await fixedCopies(receipt.directory);
 await noLinks(parent);await mkdir(parent,{recursive:true});const directory=await mkdtemp(path.join(parent,'owned-speech-'));
 await copyFile(receipt.snapshot,path.join(directory,'windows-speech.cs'),1);
 await copyFile(receipt.executable,path.join(directory,'MuseBenchSpeech.exe'),1);
 const receiptFile=path.join(directory,'build.json');await writeFile(receiptFile,bytes,{flag:'wx'});
 const binding={schemaVersion:1,purpose:'verified-speech-copy-v1',directory,repositorySource:source,originalReceiptFile,originalReceiptSha256:receiptSha,sourceSha256:sourceSha,exeSha256:exeSha};
 await writeFile(path.join(directory,'rebind.json'),JSON.stringify(binding,null,2)+'\n',{flag:'wx'});
 return verifyOwnedSpeechFixture(receipt,{receiptFile});
}
export async function verifyOwnedSpeechFixture(receipt,{receiptFile=path.join(receipt?.directory??'','build.json')}={}){
 const directory=localDirectory(receiptFile),fixed=await fixedReceipt(receiptFile);
 if(JSON.stringify(receipt)!==JSON.stringify(fixed.receipt))throw Error('Speech fixture receipt mismatch.');
 const files=await fixedCopies(directory);
 if(directory===receipt.directory){
  if(receipt.snapshot!==files.snapshot||receipt.executable!==files.executable)throw Error('Invalid original speech paths.');
  return receipt;
 }
 const rebindReceipt=path.join(directory,'rebind.json'),binding=JSON.parse(await regular(rebindReceipt,65536));
 if(!exact(binding,['schemaVersion','purpose','directory','repositorySource','originalReceiptFile','originalReceiptSha256','sourceSha256','exeSha256'])||binding.schemaVersion!==1||binding.purpose!=='verified-speech-copy-v1'||binding.directory!==directory||binding.repositorySource!==source||binding.originalReceiptFile!==path.join(receipt.directory,'build.json')||binding.originalReceiptSha256!==receiptSha||binding.sourceSha256!==sourceSha||binding.exeSha256!==exeSha)throw Error('Speech copy ownership/provenance mismatch.');
 // These resolved paths are local assembly inputs, never a replacement for the
// immutable original build record that is shipped and verified by the runtime.
 return {...receipt,directory,...files,rebindReceipt};
}
