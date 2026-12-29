import path from 'node:path';
import {lstat,readFile,open,mkdir,writeFile,rm,realpath} from 'node:fs/promises';
import {randomUUID,createHash} from 'node:crypto';
import {inspectManagedPath} from './ordinary-managed-git.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const limit=1024*1024,totalLimit=16*1024*1024;
const unsupported=()=>{throw Error('Managed raw Git supports at most 256 regular files / 16 MiB, 1 MiB per file, without attributes, conversions, submodules, links or special Windows paths. Use the original controller for other repositories.');};
export function managedGitName(name){
 if(typeof name!=='string'||!name||name.length>220||!name.isWellFormed()||name.includes('\\')||/[\x00-\x1f\x7f-\x9f<>:"|?*]/.test(name)||name.split('/').some(part=>!part||part==='.'||part==='..'||/[. ]$/.test(part)||/^\.git(?:$|attributes$|modules$)/i.test(part)||/^git~[1-9]/i.test(part)||/^(con|prn|aux|nul|conin\$|conout\$|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(part)))unsupported();return name;
}
// Comparison keys are deliberately conservative; never normalize a name used
// in Git, the index or the filesystem. Different spellings of the same parent
// are refused before writes, as are file/directory prefix collisions.
export function managedGitNames(){
 const entries=new Map();
 return name=>{managedGitName(name);const parts=name.split('/');for(let i=1;i<=parts.length;i++){
  const spelling=parts.slice(0,i).join('/'),kind=i===parts.length?'file':'directory';
  const key=spelling.normalize('NFC').toUpperCase().toLowerCase(),before=entries.get(key);
  if(before&&(before.spelling!==spelling||before.kind!==kind||kind==='file'))unsupported();
  entries.set(key,{spelling,kind});
 }return name;};
}
export async function rawGitConfiguration(git,root,common){
 const config=await git(root,['config','--null','--list']);
 for(const entry of config.split('\0')){const at=entry.indexOf('\n'),key=entry.slice(0,at).toLowerCase(),value=entry.slice(at+1).toLowerCase();
  if(key.startsWith('filter.')||['core.autocrlf','core.eol','core.symlinks','core.sparsecheckout','core.sparsecheckoutcone','extensions.worktreeconfig','core.excludesfile'].includes(key)&&!['false',''].includes(value))unsupported();
 }
 for(const relative of ['info/attributes','objects/info/alternates','objects/info/http-alternates']){try{if((await lstat(path.join(common,relative))).size>0)unsupported();}catch(error){if(error.code!=='ENOENT')throw error;}}
 return sha(config);
}
export async function prepareRawTree({git,root,common,commit}){
 const config=await rawGitConfiguration(git,root,common),raw=await git(root,['ls-tree','-r','-z','--full-tree',commit]),entries=raw.split('\0').filter(Boolean);if(entries.length>256)unsupported();
 const acceptName=managedGitNames(),rows=[];let total=0;
 for(const entry of entries){const match=/^(100644|100755) blob ([a-f0-9]{40}(?:[a-f0-9]{24})?)\t(.+)$/s.exec(entry);if(!match)unsupported();const [,mode,oid,name]=match;acceptName(name);const size=Number(await git(root,['cat-file','-s',oid]));if(!Number.isSafeInteger(size)||size<0||size>limit||(total+=size)>totalLimit)unsupported();const bytes=await git(root,['cat-file','blob',oid],{binary:true});if(bytes.length!==size)unsupported();rows.push({mode,oid,name,bytes});}
 return {config,rows};
}
export async function materializeRawTree({git,owner,root,common,item,prepared,authorize}){
 if(await rawGitConfiguration(git,root,common)!==prepared.config)throw Error('Git configuration changed.');await authorize();
 await git(root,['worktree','add','--no-checkout','-b',item.branch,'--',item.path,item.commit]);
 await inspectManagedPath(item.path,{directory:true});
 for(const row of prepared.rows){const target=path.join(item.path,...row.name.split('/')),parent=path.dirname(target);await mkdir(parent,{recursive:true});await inspectManagedPath(parent,{directory:true});await writeFile(target,row.bytes,{flag:'wx'});}
 // read-tree only installs the already reviewed tree into this NEW worktree's
 // own index. It does not update any working file or the source user's index.
 await git(item.path,['read-tree',item.commit]);
 await authorize();if(await rawGitConfiguration(git,root,common)!==prepared.config)throw Error('Git configuration changed after materialization; inspect retained worktree.');
 for(const row of prepared.rows)if(sha(await readFile(path.join(item.path,...row.name.split('/'))))!==sha(row.bytes))throw Error('Materialized worktree changed.');
}
export async function archiveRawWorktree({git,owner,root,common,item,authorize,onWrite,publish}){
 const config=await rawGitConfiguration(git,item.path,common),index=await owner.privatePath(randomUUID()+'.index'),environment={GIT_INDEX_FILE:index};
 const names=[...new Set((await git(item.path,['ls-files','-z','--cached','--others','--exclude-standard'])).split('\0').filter(Boolean))];if(names.length>256)unsupported();
 const indexBefore=await git(item.path,['ls-files','--stage','-z']);const modes=new Map(indexBefore.split('\0').filter(Boolean).map(row=>{const i=row.indexOf('\t');if(!/^(100644|100755) [a-f0-9]{40,64} 0\t/.test(row))unsupported();return [row.slice(i+1),row.slice(0,6)];}));
 let total=0;const held=[],missing=[],rows=[],acceptName=managedGitNames();for(const name of names)acceptName(name);
 try{
  for(const name of names){const target=path.join(item.path,...name.split('/'));
   let identity;try{identity=await inspectManagedPath(target);}catch(error){if(error.code==='ENOENT'){missing.push(target);continue;}throw error;}
   if(identity.size>limit||(total+=identity.size)>totalLimit)unsupported();const file=await open(target,'r');held.push({file,target,identity});const stat=await file.stat();if(stat.ino!==identity.ino)throw Error('Archive file identity changed.');const bytes=await file.readFile();if(bytes.length!==identity.size)throw Error('Archive file changed during read.');held.at(-1).digest=sha(bytes);const blob=await owner.privatePath(randomUUID()+'.blob');await writeFile(blob,bytes,{flag:'wx'});
   try{onWrite();const oid=await git(item.path,['hash-object','-w','--no-filters','--',blob]);rows.push({name,mode:modes.get(name)??'100644',oid});}finally{await rm(blob,{force:true});}
  }
  const unchanged=async()=>{await authorize();if(await git(item.path,['ls-files','--stage','-z'])!==indexBefore)throw Error('Source staging changed during archive.');if(await rawGitConfiguration(git,item.path,common)!==config)throw Error('Git configuration changed.');for(const row of held){const now=await inspectManagedPath(row.target);if(now.ino!==row.identity.ino||now.dev!==row.identity.dev||sha(await readFile(row.target))!==row.digest)throw Error('Archive file changed.');}for(const target of missing){try{await lstat(target);throw Error('Deleted archive file reappeared.');}catch(error){if(error.code!=='ENOENT')throw error;}}const latest=[...new Set((await git(item.path,['ls-files','-z','--cached','--others','--exclude-standard'])).split('\0').filter(Boolean))];if(JSON.stringify(latest)!==JSON.stringify(names))throw Error('Archive inventory changed.');};
  await unchanged();await git(item.path,['read-tree','--empty'],{environment});
  for(const row of rows)await git(item.path,['update-index','--add','--cacheinfo',row.mode,row.oid,row.name],{environment});
  onWrite();const tree=await git(item.path,['write-tree'],{environment}),parent=await git(item.path,['rev-parse','HEAD']),commit=await git(item.path,['commit-tree','--no-gpg-sign',tree,'-p',parent,'-m','MuseBench retained worktree snapshot']),ref=`refs/musebench/archives/${item.id}/${randomUUID()}`;
  await unchanged();await git(item.path,['update-ref',ref,commit,'0'.repeat(commit.length)]);await unchanged();
  Object.assign(item,{status:'archived',archiveCommit:commit,archiveRef:ref,archivedAt:new Date().toISOString(),archiveFiles:rows.length});await publish(item);return item;
 }finally{for(const row of held)await row.file.close();await rm(index,{force:true});await rm(index+'.lock',{force:true});}
}
