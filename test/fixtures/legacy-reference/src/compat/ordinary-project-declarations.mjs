import path from 'node:path';
import {lstat,realpath} from 'node:fs/promises';
import {mcpTransport,projectDiscoveryOverlays} from '../runtime/project-mcp.mjs';
const object=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const eq=(a,b)=>process.platform==='win32'?a.toLowerCase()===b.toLowerCase():a===b;
// Project declarations are direct MCP overlays, not eligible on-demand sources.
// Reuse the original bounded UTF-8 reader; never inspect parent or user config.
export async function readProjectDiscoveryDeclarations(root){
 const resolved=path.resolve(root),actual=await realpath(root),info=await lstat(root,{bigint:true});
 if(!eq(resolved,actual)||info.isSymbolicLink()||!info.isDirectory())throw Error('Project owner unavailable.');
 const identity=[String(info.dev),String(info.ino),String(info.birthtimeNs)];
 const rows=[],revisions=[];let ignored=0;
 for await(const {origin,servers:map,revision} of projectDiscoveryOverlays(actual,{boundary:actual})){
  revisions.push([origin,revision]);if(!map)continue;
  if(Object.keys(map).length>250)throw Error('Project declarations exceed review limits.');
  for(const [name,entry] of Object.entries(map)){
   if(!/^[A-Za-z][A-Za-z0-9_. -]{0,79}$/.test(name)||/^(?:sk-|ghp_|github_pat_|xox[baprs]-)/i.test(name)||/(?:token|secret|password|api[_. -]?key|bearer|credential)/i.test(name)||/[A-Za-z0-9]{25}/.test(name)||!object(entry)){ignored++;continue;}
   const kind=mcpTransport(entry),stdio=kind==='stdio'&&typeof entry.command==='string'&&!!entry.command&&!entry.url,remote=kind==='streamable-http'&&typeof entry.url==='string'&&!!entry.url&&!entry.command;
   rows.push({origin,name,transport:stdio?'stdio':remote?'streamable-http':'unknown'});
  }
 }
 rows.sort((a,b)=>a.origin.localeCompare(b.origin)||a.name.localeCompare(b.name));
 const after=await lstat(root,{bigint:true});if(!eq(await realpath(root),actual)||!after.isDirectory()||after.isSymbolicLink()||JSON.stringify(identity)!==JSON.stringify([String(after.dev),String(after.ino),String(after.birthtimeNs)]))throw Error('Project owner changed.');
 return {rows:rows.slice(0,50),withheld:ignored+Math.max(0,rows.length-50),identity,revisions};
}
