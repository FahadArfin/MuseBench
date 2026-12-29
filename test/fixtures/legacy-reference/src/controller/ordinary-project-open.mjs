import {randomUUID} from 'node:crypto';
import {lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {isDeepStrictEqual} from 'node:util';
import {codeError} from '../shared/native-code-protocol.mjs';

export const ordinaryProjectOpen=Symbol('ordinary user-selected project');
const fail=()=>{throw codeError('stale','The selected directory grant or navigation owner changed.');};
// Private inherited native channel only. The native owner holds the selected
// directory and every parent across registration, source mutation and receipt.
// authorizeProject retains the ordinary profile's existing managed-root limit.
export function createOrdinaryProjectGrants({selection,authorizeProject,assertCurrent,now=Date.now}){
 const grants=new Map();
 const current=grant=>{const selected=selection();if(now()>=grant.expires||selected.selection!==grant.selection||!isDeepStrictEqual(selected.target,grant.target))fail();};
 async function verify(grant,selected=true){
  await assertCurrent();if(selected)current(grant);
  const root=await realpath(grant.path);if(root!==grant.path||await authorizeProject(root)!==root)fail();
  const info=await lstat(root,{bigint:true});
  if(!info.isDirectory()||info.isSymbolicLink()||info.ino<=0n||String(info.ino)!==grant.index||!(String(info.dev)===grant.volume||process.platform==='win32'&&info.dev===0n))fail();
  await assertCurrent();if(selected)current(grant);
 }
 return{
  async register(input){
   const keys=['target','selection','path','volume','index'];
   if(!input||typeof input!=='object'||Object.keys(input).length!==keys.length||keys.some(k=>!Object.hasOwn(input,k))||typeof input.path!=='string'||input.path.length>32768||!path.isAbsolute(input.path)||typeof input.selection!=='string'||!input.selection||input.selection.length>4096||!/^\d{1,20}$/.test(input.volume)||!/^\d{1,20}$/.test(input.index))fail();
   for(const [key,row]of grants)if(now()>=row.expires)grants.delete(key);
   if(grants.size>=8)throw codeError('capacity','Directory selection capacity reached.');
   await assertCurrent();await authorizeProject(input.path);
   const grant={...structuredClone(input),path:await realpath(input.path),expires:now()+30000};await verify(grant);
   const capability=randomUUID();grants.set(capability,grant);return{capability};
  },
  async consume(params){
   const grant=grants.get(params.projectCapability);grants.delete(params.projectCapability);
   if(!grant||params.expected.selection!==grant.selection||!isDeepStrictEqual(params.target,grant.target))fail();
   await verify(grant);return{path:grant.path,assertCurrent:()=>verify(grant),verifyIdentity:()=>verify(grant,false)};
  },
 };
}
