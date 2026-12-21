// Explicit fixture build only. Never imported by the application runtime.
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {readFile,writeFile,mkdir,mkdtemp,realpath} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {noLinks} from './rust-pilot-artifact.mjs';
const execute=promisify(execFile), repo=path.resolve(fileURLToPath(new URL('../',import.meta.url)));
const hash=b=>createHash('sha256').update(b).digest('hex');
const source=path.join(repo,'native/windows-job-owned-broker.cs');
const parent=path.join(repo,'artifacts/rust-migration-continuation');
const hex=s=>typeof s==='string'&&/^[a-f0-9]{64}$/.test(s);
export async function buildOwnedBrokerFixture(){
 if(process.platform!=='win32')throw Error('Windows fixture compiler required');
 await noLinks(source); const bytes=await readFile(source);
 const compiler=await realpath(path.join(process.env.SystemRoot??'C:\\Windows','Microsoft.NET','Framework64','v4.0.30319','csc.exe'));
 await noLinks(compiler); const compilerHash=hash(await readFile(compiler));
 await noLinks(parent);await mkdir(parent,{recursive:true});const directory=await mkdtemp(path.join(parent,'owned-broker-'));
 const snapshot=path.join(directory,'windows-job-owned-broker.cs'), executable=path.join(directory,'MuseBenchJob.exe');
 await writeFile(snapshot,bytes,{flag:'wx'});
 const args=['/nologo','/target:exe','/platform:anycpu','/optimize+','/r:System.Web.Extensions.dll',`/out:${executable}`,snapshot];
 await execute(compiler,args,{windowsHide:true,shell:false,timeout:30000,maxBuffer:65536});
 const binary=await readFile(executable);await noLinks(compiler);
 if(await realpath(compiler)!==compiler||hash(await readFile(compiler))!==compilerHash)throw Error('Fixture compiler changed during build');
 await noLinks(source);
 if(hash(await readFile(source))!==hash(bytes)||hash(await readFile(snapshot))!==hash(bytes))throw Error('Fixture source changed during build');
 const receipt={schemaVersion:1,purpose:'current-owned-broker-fixture',directory,repositorySource:source,source:'native/windows-job.cs',sourceSha256:hash(bytes),snapshot,executable,exeSha256:hash(binary),compiler:{path:compiler,sha256:compilerHash},builtAt:new Date().toISOString()};
 await writeFile(path.join(directory,'build.json'),JSON.stringify(receipt,null,2)+'\n',{flag:'wx'});return receipt;
}
export async function verifyOwnedBrokerFixture(receipt){
 if(!receipt||receipt.schemaVersion!==1||receipt.purpose!=='current-owned-broker-fixture'||receipt.repositorySource!==source||receipt.source!=='native/windows-job.cs'||!hex(receipt.sourceSha256)||!hex(receipt.exeSha256)||!hex(receipt.compiler?.sha256)||typeof receipt.builtAt!=='string'||!Number.isFinite(Date.parse(receipt.builtAt)))throw Error('Invalid fixture receipt');
 const directory=receipt.directory;
 if(typeof directory!=='string'||path.dirname(directory)!==parent||!/^owned-broker-[A-Za-z0-9]+$/.test(path.basename(directory))||receipt.snapshot!==path.join(directory,'windows-job-owned-broker.cs')||receipt.executable!==path.join(directory,'MuseBenchJob.exe'))throw Error('Invalid fixture paths');
 const compiler=await realpath(path.join(process.env.SystemRoot??'C:\\Windows','Microsoft.NET','Framework64','v4.0.30319','csc.exe'));
 if(receipt.compiler.path!==compiler)throw Error('Invalid fixture compiler');
 for(const [file,digest] of [[source,receipt.sourceSha256],[receipt.snapshot,receipt.sourceSha256],[receipt.executable,receipt.exeSha256],[compiler,receipt.compiler.sha256]]){await noLinks(file);if(hash(await readFile(file))!==digest)throw Error('Fixture build binding mismatch');}
 const disk=JSON.parse(await readFile(path.join(directory,'build.json'),'utf8'));
 if(JSON.stringify(disk)!==JSON.stringify(receipt))throw Error('Fixture receipt mismatch');return receipt;
}
