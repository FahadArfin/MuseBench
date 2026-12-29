// Private finite Git owner for ordinary managed worktrees. No renderer argv,
// PATH discovery, provider, checkout filter or generic command capability.
import path from 'node:path';
import {mkdir,mkdtemp,lstat,realpath,open,readFile,writeFile,readdir,rm,rmdir} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {createJobSpawner} from '../runtime/windows-job.mjs';
const digest=b=>createHash('sha256').update(b).digest('hex');
// -z filenames must not lose an initial U+FEFF or replace malformed bytes.
export const decodeManagedGitOutput=bytes=>new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(bytes);
// Git for Windows 2.49.0.windows.1; PE import closure contains these five DLLs.
// Windows system DLLs remain part of the host OS, not this application payload.
export const MANAGED_GIT_PINS=Object.freeze({
 'git.exe':'fe0e064c8283dc50b1ce11a8b90d2ec1b68b5dc714ff0b8a8534bb9c43d1d02e',
 'libiconv-2.dll':'ff31fa811f9c07cc7fdaa68c9e8bca3a7b4fdf6e0a079a58175ea58ba139c7ae',
 'libintl-8.dll':'a0b53becf2f7a3ebb98390dddad3eb28028725b42577b088cb5dd14fd9fa84c8',
 'libpcre2-8-0.dll':'21d741e2c5089776a535587cd5fcd933b51054e16bf8e50855e74e68b3790228',
 'libwinpthread-1.dll':'ec38f2cade6b19a468d6498d311e988e8feb25fe9a26befd1b01fbcebcbe32e5',
 'zlib1.dll':'cb7ab3788d10940df874acd97b1821bbb5ee4a91f3eec11982bb5bf7a3c96443',
});
const fail=message=>{throw Object.assign(Error(message),{code:'unavailable'});};
const contains=(root,file)=>{const rel=path.relative(root,file);return !rel||!path.isAbsolute(rel)&&rel!=='..'&&!rel.startsWith('..'+path.sep);};
export async function inspectManagedPath(file,{directory=false}={}){
 if(typeof file!=='string'||!path.isAbsolute(file)||process.platform==='win32'&&!/^[A-Za-z]:[\\/]/.test(file))fail('Absolute managed path required.');
 let current=path.parse(file).root;
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);if((await lstat(current)).isSymbolicLink())fail('Linked managed path unavailable.');}
 const stat=await lstat(file);if(directory?!stat.isDirectory():!stat.isFile())fail('Managed path type changed.');
 if((await realpath(file)).toLowerCase()!==path.resolve(file).toLowerCase())fail('Managed path identity changed.');
 return {dev:stat.dev,ino:stat.ino,size:stat.size,mtimeMs:stat.mtimeMs};
}
// Staging is private to the host, after source pin validation. Cleanup never
// recursively removes a directory: it unlinks only the same created file with
// its own expected bytes (or partial prefix), then removes empty owned dirs.
export async function stageManagedGitTools(dataDir,images,{writeImage=async(file,bytes)=>file.writeFile(bytes)}={}){
 const home=await mkdtemp(path.join(dataDir,'managed-git-')),homeIdentity=await inspectManagedPath(home,{directory:true});
 const bin=path.join(home,'bin'),hooks=path.join(home,'no-hooks'),created=[];let binIdentity;
 const same=async(file,before,directory=false)=>{try{const now=await inspectManagedPath(file,{directory});return now.dev===before.dev&&now.ino===before.ino;}catch{return false;}};
 const create=async(file,bytes)=>{
  const held=await open(file,'wx');
  try{const identity=await inspectManagedPath(file);if((await held.stat()).ino!==identity.ino)throw Error('Staged Git file changed.');created.push({file,identity,bytes});await writeImage(held,bytes,file);}finally{await held.close();}
 };
 try{
  await mkdir(bin);binIdentity=await inspectManagedPath(bin,{directory:true});
  await create(hooks,Buffer.alloc(0));
  for(const [name,bytes]of images){if(!Object.hasOwn(MANAGED_GIT_PINS,name))throw Error('Unexpected private Git image.');await create(path.join(bin,name),bytes);}
  return {home,bin,hooks,executable:path.join(bin,'git.exe')};
 }catch(error){
  if(await same(home,homeIdentity,true)){
   for(const row of created.reverse())try{
    if(path.dirname(row.file)===bin&&(!binIdentity||!await same(bin,binIdentity,true)))continue;
    if(!await same(row.file,row.identity))continue;
    const current=await lstat(row.file);if(current.nlink!==1||current.size>row.bytes.length)continue;
    const actual=await readFile(row.file);if(!actual.equals(row.bytes.subarray(0,actual.length)))continue;
    if(await same(row.file,row.identity))await rm(row.file);
   }catch{/* Keep anything whose identity/content could not be confirmed. */}
   if(binIdentity&&await same(bin,binIdentity,true))await rmdir(bin).catch(()=>{});
   if(await same(home,homeIdentity,true))await rmdir(home).catch(()=>{});
  }
  throw error;
 }
}
// The installed Git version is intentionally narrow. An update requires a new
// reviewed pin set; a missing or changed installation never falls back to PATH.
export function createManagedGitOwner({dataDir,helperPath,assertCurrent,authorizeDirectory}){
 let opening,tool,closed=false,uncertain=false,active=null,operationDeadline=0;const receipts=[];
 const spawn=createJobSpawner({helperPath});
 const current=async()=>{if(closed||uncertain)fail('Managed Git owner unavailable; reopen and inspect retained state.');if(operationDeadline&&Date.now()>=operationDeadline)fail('Managed Git operation exceeded its 90 second bound.');await assertCurrent();};
 async function initialize(){
  await current();if(process.platform!=='win32')fail('Managed Git requires the Windows owned-process helper.');
  const installed='C:\\Program Files\\Git\\mingw64\\bin';
  await inspectManagedPath(helperPath);
  await inspectManagedPath(installed,{directory:true});
  await inspectManagedPath(dataDir,{directory:true});
  // Reject an unsupported installation before creating any private tool files.
  const images=new Map();
  for(const [name,hash] of Object.entries(MANAGED_GIT_PINS)){
   const source=path.join(installed,name);
   await inspectManagedPath(source);
   const held=await open(source,'r');
   try{
    if((await held.stat()).size>8*1024*1024)fail('Git tool exceeds pin bound.');
    const bytes=await held.readFile();
    if(digest(bytes)!==hash)fail('This Git installation is not the reviewed managed Git version.');
    images.set(name,bytes);
   }finally{await held.close();}
  }
  return stageManagedGitTools(dataDir,images);
 }
 async function ready(){return tool??(tool=await(opening??=initialize()));}
 async function verify(){await current();const t=await ready();await inspectManagedPath(t.home,{directory:true});await inspectManagedPath(t.bin,{directory:true});if((await inspectManagedPath(t.hooks)).size!==0)fail('Managed Git hooks guard changed.');for(const [name,hash]of Object.entries(MANAGED_GIT_PINS))if(digest(await readFile(path.join(t.bin,name)))!==hash)fail('Managed Git executable changed.');return t;}
 async function metadata(root){
  const marker=path.join(root,'.git'),stat=await lstat(marker);if(stat.isSymbolicLink())fail('Linked Git metadata unavailable.');
  let gitDir=marker;
  if(stat.isFile()){if(stat.size>4096)fail('Git pointer exceeds bound.');const match=/^gitdir: ([^\r\n]+)\r?\n?$/.exec(await readFile(marker,'utf8'));if(!match)fail('Git pointer unavailable.');gitDir=path.resolve(root,match[1]);}
  await inspectManagedPath(gitDir,{directory:true});if(await authorizeDirectory(gitDir)!==gitDir)fail('Git directory outside owned roots.');
  let common=gitDir;try{const file=path.join(gitDir,'commondir');if((await inspectManagedPath(file)).size>4096)fail('Git common pointer exceeds bound.');const value=(await readFile(file,'utf8')).trim();if(!value||/[\r\n\0]/.test(value))fail('Git common pointer unavailable.');common=path.resolve(gitDir,value);}catch(error){if(error.code!=='ENOENT')throw error;}
  await inspectManagedPath(common,{directory:true});if(await authorizeDirectory(common)!==common)fail('Git common directory outside owned roots.');
  // Git follows filesystem links in metadata too. Reject them, including
  // alternates and nonordinary linked configs, before every finite command.
  let count=0;async function walk(dir){for(const row of await readdir(dir,{withFileTypes:true})){if(++count>8192)fail('Managed Git metadata exceeds inspection bound.');const file=path.join(dir,row.name),st=await lstat(file);if(st.isSymbolicLink())fail('Linked Git metadata unavailable.');if(st.isDirectory())await walk(file);else if(!st.isFile())fail('Special Git metadata unavailable.');}}
  await walk(common);if(common!==gitDir)await walk(gitDir);
  for(const base of new Set([common,gitDir]))for(const name of ['config','config.worktree'])try{const file=path.join(base,name),info=await inspectManagedPath(file);if(info.size>65536)fail('Git configuration exceeds bound.');if(/^\s*\[\s*include(?:if)?(?:\s|\])/im.test(await readFile(file,'utf8')))fail('Included Git configuration unavailable in managed operations.');}catch(error){if(error.code!=='ENOENT')throw error;}
  for(const relative of ['objects/info/alternates','objects/info/http-alternates'])try{if((await lstat(path.join(common,relative))).size)fail('Alternate Git objects unavailable.');}catch(error){if(error.code!=='ENOENT')throw error;}
  return {gitDir,common};
 }
 async function run(root,args,{environment={},binary=false}={}){
  const t=await verify();if(active)fail('A managed Git operation is already running.');
  if(await authorizeDirectory(root)!==root)fail('Managed Git project authority changed.');await inspectManagedPath(root,{directory:true});const meta=await metadata(root);
  // This function is retained only by the source service. The finite callers
  // below never pass a shell command or repository-provided executable.
  if(!Array.isArray(args)||!['rev-parse','branch','worktree','ls-files','ls-tree','config','check-ref-format','show-ref','cat-file','read-tree','hash-object','update-index','write-tree','commit-tree','update-ref'].includes(args[0])||args.some(x=>typeof x!=='string'||x.includes('\0')))fail('Unsupported managed Git operation.');
  const env={SystemRoot:process.env.SystemRoot??'C:\\Windows',WINDIR:process.env.SystemRoot??'C:\\Windows',PATH:path.join(process.env.SystemRoot??'C:\\Windows','System32'),HOME:t.home,USERPROFILE:t.home,TEMP:t.home,TMP:t.home,GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'NUL',GIT_TERMINAL_PROMPT:'0',GIT_NO_LAZY_FETCH:'1',GIT_NO_REPLACE_OBJECTS:'1',GIT_OPTIONAL_LOCKS:'0',GIT_ATTR_NOSYSTEM:'1',GIT_COMMON_DIR:meta.common,GIT_AUTHOR_NAME:'MuseBench archive',GIT_AUTHOR_EMAIL:'archive@musebench.local',GIT_COMMITTER_NAME:'MuseBench archive',GIT_COMMITTER_EMAIL:'archive@musebench.local'};
  for(const [key,value]of Object.entries(environment)){if(key!=='GIT_INDEX_FILE'||!contains(t.home,value))fail('Private Git index authority unavailable.');env[key]=value;}
  const argv=['--no-pager','--no-replace-objects','--no-lazy-fetch','-c',`core.hooksPath=${t.hooks}`,'-c','core.fsmonitor=false','-c','core.untrackedCache=false','-c','core.attributesFile=NUL','-c','core.sshCommand=','-c','credential.helper=','-c','protocol.allow=never','-c','protocol.file.allow=never','-c','submodule.recurse=false','-c','commit.gpgSign=false','-c','gc.auto=0','-c','maintenance.auto=false','-C',root,'--git-dir',meta.gitDir,'--work-tree',root,...args];
  return new Promise((resolve,reject)=>{
   const chunks=[];let size=0,failed=false,timedOut=false;const child=spawn(t.executable,argv,{cwd:t.home,env});active=child;
   const timer=setTimeout(()=>{timedOut=true;void child.stop();},Math.max(1,Math.min(15000,operationDeadline?operationDeadline-Date.now():15000)));
   child.stdout.on('data',bytes=>{size+=bytes.length;if(size>2*1024*1024){failed=true;void child.stop();}else chunks.push(bytes);});child.stderr.on('data',()=>{});child.on('error',()=>{failed=true;});
   child.once('close',async code=>{clearTimeout(timer);active=null;const cleanup=child.cleanupConfirmed===true;receipts.push({exitCode:code,cleanupConfirmed:cleanup,reason:child.terminationReason});if(receipts.length>1024)receipts.shift();
    if(!cleanup){uncertain=true;reject(Object.assign(Error('Managed Git process cleanup is unknown; retain partial state.'),{code:'unknown'}));return;}
    if(code!==0||failed||timedOut||child.terminationReason!=='rootExit'){reject(Error(`Managed Git ${args[0]} failed (exit ${code}, timeout ${timedOut}); retained files were not removed.`));return;}
    try{await current();const bytes=Buffer.concat(chunks);if(binary)resolve(bytes);else{const value=decodeManagedGitOutput(bytes);resolve(args.includes('-z')?value:value.trim());}}catch(error){reject(error);}
   });
  });
 }
 return Object.freeze({run,beginOperation(){if(closed||uncertain||operationDeadline)fail('Managed Git operation owner busy.');operationDeadline=Date.now()+90000;return ()=>{operationDeadline=0;};},async privatePath(name){const t=await verify();if(!/^[a-zA-Z0-9-]+\.(index|blob)$/.test(name))fail('Invalid private Git file.');return path.join(t.home,name);},async available(){try{await verify();return true;}catch{return false;}},receipts:()=>structuredClone(receipts),async close(){closed=true;if(active&&!await active.stop())uncertain=true;if(uncertain)throw Error('Managed Git cleanup unconfirmed.');if(tool){await inspectManagedPath(tool.home,{directory:true});for(const [name,hash]of Object.entries(MANAGED_GIT_PINS)){const file=path.join(tool.bin,name);await inspectManagedPath(file);if(digest(await readFile(file))!==hash)throw Error('Managed Git retained tool changed.');}for(const name of Object.keys(MANAGED_GIT_PINS))await rm(path.join(tool.bin,name));await rmdir(tool.bin);if((await inspectManagedPath(tool.hooks)).size!==0)throw Error('Managed Git guard changed.');await rm(tool.hooks);await rmdir(tool.home).catch(error=>{if(error.code!=='ENOTEMPTY')throw error;});}}});
}
