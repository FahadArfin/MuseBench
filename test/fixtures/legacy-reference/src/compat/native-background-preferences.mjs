// Disposable inherited-host preference boundary. Electron keeps its default
// loader/store; this fixed file is checked before the fixture engine is built.
import {lstat,realpath,open,rename,rm} from 'node:fs/promises';
import {randomUUID} from 'node:crypto';
import path from 'node:path';

const LIMIT=4096;
const unavailable=()=>Object.assign(Error('Fixture background preference unavailable.'),{code:'unavailable'});
// Windows path lstat may report dev=0 while fstat supplies the volume id.
// Keep file-id/birth identity and compare the volume whenever both expose it.
const same=(a,b)=>a.ino===b.ino&&a.birthtimeNs===b.birthtimeNs&&(a.dev===0n||b.dev===0n||a.dev===b.dev);
export async function openNativeBackgroundPreferences({fixtureRoot,dataDir}){
 const root=path.resolve(fixtureRoot),dir=path.resolve(dataDir),relative=path.relative(root,dir),parts=relative.split(path.sep);
 if(parts.length!==2||parts[0]!=='profiles'||!parts[1]||parts[1]==='..'||path.isAbsolute(relative))throw unavailable();
 const file=path.join(dir,'background-engine.json');
 async function ancestors(){
  for(const entry of [root,path.join(root,'profiles'),dir]){
   const info=await lstat(entry);
   if(!info.isDirectory()||info.isSymbolicLink()||await realpath(entry)!==entry)throw unavailable();
  }
 }
 async function checked(){
  await ancestors();let info;
  try{info=await lstat(file,{bigint:true});}catch(error){if(error.code==='ENOENT')return null;throw error;}
  if(!info.isFile()||info.isSymbolicLink()||info.nlink!==1n||info.size>BigInt(LIMIT)||await realpath(file)!==file)throw unavailable();
  return info;
 }
 async function read(){
  const expected=await checked();if(!expected)return null;
  const handle=await open(file,'r');
  try{
   const before=await handle.stat({bigint:true});
   // open may follow a substituted final link, but no bytes are read until the
   // opened object matches the checked single-link regular file.
   if(!before.isFile()||before.nlink!==1n||before.size>BigInt(LIMIT)||!same(before,expected))throw unavailable();
   const bytes=Buffer.alloc(LIMIT+1);let length=0;
   while(length<bytes.length){const result=await handle.read(bytes,length,bytes.length-length,null);if(!result.bytesRead)break;length+=result.bytesRead;}
   const after=await handle.stat({bigint:true}),current=await checked();
   if(length>LIMIT||!current||!same(after,current)||!same(before,after)||after.size!==before.size||after.mtimeNs!==before.mtimeNs||after.ctimeNs!==before.ctimeNs)throw unavailable();
   return bytes.subarray(0,length).toString('utf8');
  }finally{await handle.close();}
 }
 let saved;
 try{saved=await read();}catch{throw unavailable();}
 return {
  load:()=>saved===null?undefined:JSON.parse(saved),
  async save(enabled){
   let temp;
   try{
    const expected=await checked();temp=path.join(dir,`.background-engine-${randomUUID()}.tmp`);
    const handle=await open(temp,'wx',0o600);
    try{await handle.writeFile(JSON.stringify({version:1,enabled}));await handle.sync();}finally{await handle.close();}
    const current=await checked();
    if(expected? !current||!same(expected,current):current!==null)throw unavailable();
    // rename replaces the fixed directory entry, never follows a substituted
    // final symlink. Ancestors were rechecked immediately before this commit.
    await rename(temp,file);temp=null;
   }catch{throw unavailable();}finally{if(temp)await rm(temp,{force:true});}
  },
 };
}
