// Read-only metadata projection of the original retained Studio brand store.
import path from 'node:path';
import {lstat,open,realpath} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {validateBrandKit} from '../shared/work-brands.mjs';
const same=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
async function snapshot(root){
 let dir=root;
 for(const part of ['studio','brands']){dir=path.join(dir,part);let info;try{info=await lstat(dir);}catch(e){if(e.code==='ENOENT')return project(null);throw e;}if(!info.isDirectory()||info.isSymbolicLink()||!same(await realpath(dir),dir))throw Error('Brand owner changed.');}
 const file=path.join(dir,'brand-kits.json');let before;try{before=await lstat(file,{bigint:true});}catch(e){if(e.code==='ENOENT')return project(null);throw e;}
 if(!before.isFile()||before.isSymbolicLink()||before.nlink!==1n||before.size>2097152n||!same(await realpath(file),file))throw Error('Brand store unavailable.');
 const handle=await open(file,'r');try{
  const held=await handle.stat({bigint:true});if(!held.isFile()||held.nlink!==1n||(before.dev!==0n&&held.dev!==before.dev)||held.ino!==before.ino||held.size!==before.size)throw Error('Brand store changed.');
  const bytes=Buffer.alloc(Number(held.size)+1);let count=0;while(count<bytes.length){const read=await handle.read(bytes,count,bytes.length-count,count);if(!read.bytesRead)break;count+=read.bytesRead;}
  const after=await handle.stat({bigint:true}),named=await lstat(file,{bigint:true});if(BigInt(count)!==held.size||after.size!==held.size||after.mtimeNs!==held.mtimeNs||named.isSymbolicLink()||named.nlink!==1n||(named.dev!==0n&&named.dev!==held.dev)||named.ino!==held.ino||!same(await realpath(file),file))throw Error('Brand store changed.');
  return project(bytes.subarray(0,count));
 }finally{await handle.close();}
}
function project(bytes){
 const saved=bytes===null?{version:1,kits:[]}:JSON.parse(bytes.toString('utf8'));
 if(saved.version!==1||!Array.isArray(saved.kits)||saved.kits.length>500)throw Error('Invalid brand library.');
 const ids=new Set(),items=saved.kits.map(value=>{const kit=validateBrandKit(value);if(ids.has(kit.id))throw Error('Duplicate brand identity.');ids.add(kit.id);return{id:kit.id,name:kit.name,colors:kit.colors,fonts:kit.fonts,textStyles:kit.textStyles};});
 return {revision:createHash('sha256').update(bytes??Buffer.from('absent')).digest('hex'),items};
}
export function createOrdinaryBrandReader({data,assertCurrent,isClosing}){
 const issued=new Map(),cursors=new Map();let serial=0,revision=null;
 return async function brands(params){
  if(isClosing()||!params||params.operation!=='brands')throw Error('Brand read unavailable.');
  const detail=params.id!==undefined;if(detail){if(Object.keys(params).sort().join(',')!=='id,operation,revision'||typeof params.id!=='string'||params.revision!==revision||!issued.has(params.id))throw Error('Brand selection changed.');}
  else if(Object.keys(params).some(key=>!['operation','cursor','revision'].includes(key))||params.cursor!==undefined&&typeof params.cursor!=='string')throw Error('Invalid brand request.');
  let offset=0;if(!detail){if(!params.cursor){serial++;issued.clear();cursors.clear();revision=null;}else{if(params.revision!==revision||!cursors.has(params.cursor))throw Error('Brand page changed.');offset=cursors.get(params.cursor);cursors.delete(params.cursor);}}
  const original=serial;await assertCurrent();const current=await snapshot(data);await assertCurrent();if(isClosing()||serial!==original)throw Error('Brand owner changed.');
  if(detail||params.cursor){if(current.revision!==revision)throw Error('Brand library changed.');}else revision=current.revision;
  if(detail){const row=current.items.find(item=>item.id===params.id);if(!row||JSON.stringify(row)!==JSON.stringify(issued.get(params.id)))throw Error('Brand selection changed.');return{revision,items:[row],nextCursor:null};}
  const items=current.items.slice(offset,offset+20);for(const item of items)issued.set(item.id,item);let nextCursor=null;if(offset+items.length<current.items.length){nextCursor=randomUUID();cursors.set(nextCursor,offset+items.length);}return{revision,items,nextCursor};
 };
}
