import path from 'node:path';
import {lstat,realpath} from 'node:fs/promises';
import {createExtensionReview} from '../runtime/extension-review.mjs';
import {mcpSettingsPath,readMcpSource} from '../runtime/project-mcp.mjs';
import {inspectDiscoverySources} from '../runtime/discovery-sources.mjs';
import {projectCodeRead} from './rust-code-projection.mjs';

const unavailable=()=>Object.assign(Error('Profile discovery inspection requires additional source ownership.'),{code:'unavailable'});

async function readOwnedConfig(root,components){
 const parents=[];
 let current=root;
 for(const component of components.slice(0,-1)){
  current=path.join(current,component);
  let stat;
  try{stat=await lstat(current,{bigint:true});}catch(error){if(error.code==='ENOENT')return null;throw error;}
  if(!stat.isDirectory()||stat.isSymbolicLink()||path.relative(await realpath(current),current)!=='')throw unavailable();
  parents.push({current,dev:stat.dev,ino:stat.ino});
 }
 const result=await readMcpSource(path.join(root,...components),{singleLink:true});
 for(const parent of parents){
  const stat=await lstat(parent.current,{bigint:true});
  if(!stat.isDirectory()||stat.isSymbolicLink()||stat.dev!==parent.dev||stat.ino!==parent.ino||path.relative(await realpath(parent.current),parent.current)!=='')throw unavailable();
 }
 return result;
}

const safeLabel=value=>typeof value==='string'&&/^[a-zA-Z0-9_.-]{1,100}$/.test(value)
 && !/^(?:sk-|ghp_|github_pat_|xox[baprs]-|AKIA[0-9A-Z]{16})/i.test(value)&&!/[A-Za-z0-9]{25}/.test(value);

function ownedPackageSources(snapshot,inventory){
 if(!snapshot||snapshot.inventoryRevision!==inventory.revision)throw unavailable();
 const paths=new Set(Object.values(inventory.doc.plugins).map(entry=>entry.cache_path));
 if(paths.size!==Object.keys(snapshot.packages??{}).length||[...paths].some(name=>!Object.hasOwn(snapshot.packages,name)))throw unavailable();
 const files=new Map();
 for(const cachePath of paths){
  const rows=snapshot.packages[cachePath],index=new Map();
  if(!Array.isArray(rows)||rows.length>256)throw unavailable();
  for(const row of rows){
   const key=row.name.toLowerCase();
   if(index.has(key))throw unavailable();
   index.set(key,row);
  }
  files.set(cachePath,index);
 }
 return {package:cachePath=>snapshot.packages[cachePath],readPluginSource(cachePath,relative){
  if(typeof relative!=='string'||path.win32.isAbsolute(relative)||relative.includes(':'))throw unavailable();
  const parts=relative.split(/[\\/]/);
  if(parts.includes('..'))throw unavailable();
  const key=parts.filter(part=>part&&part!=='.').join('/').toLowerCase();
  const row=files.get(cachePath)?.get(key);
  if(!row)return null;
  if(row.kind!=='file')throw unavailable();
  const doc=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(Buffer.from(row.data,'base64')));
  if(!doc||typeof doc!=='object'||Array.isArray(doc))throw unavailable();
  return {doc};
 }};
}

function displayable(row){
 const headers=row.headerKeys??[],environment=row.environmentKeys??[];
 if(row.eligible||row.authEligible||headers.length>100||environment.length>100||[...headers,...environment].some(key=>!safeLabel(key)))return false;
 if(row.id.startsWith('global:'))return safeLabel(row.name)&&row.id==='global:'+row.name;
 const [prefix,plugin,name,...extra]=row.id.split(':');
 return prefix==='plugin'&&!extra.length&&safeLabel(plugin)&&safeLabel(name)
  &&(row.name===plugin+' / '+name||name==='unknown'&&row.name===plugin+' / Unknown MCP declaration');
}

export async function readOrdinaryDiscovery(binding,root,readPackages){
 await binding.assertCurrent();
 if(await binding.authorizeProject(root)!==root)throw unavailable();
 const {dataDir,profile,environment}=binding;
 const settingsPath=path.join(profile,'.config','muse','settings.json');
 if(path.relative(mcpSettingsPath(environment,'win32'),settingsPath)!=='')throw unavailable();
 const [settings,inventory,reviews]=await Promise.all([
  readOwnedConfig(profile,['.config','muse','settings.json']),
  readOwnedConfig(profile,['.local','share','muse','plugins','installed.json']),
  readOwnedConfig(dataDir,['extension-reviews.json']),
 ]);
 let packages;
 if(inventory){
  const plugins=inventory.doc.plugins;
  if(!plugins||typeof plugins!=='object'||Array.isArray(plugins)||Object.keys(plugins).length>32)throw unavailable();
  if(Object.keys(plugins).some(id=>!safeLabel(id)||['constructor','prototype','__proto__'].includes(id)))throw unavailable();
  if(Object.keys(plugins).length){
   if(!readPackages)throw unavailable();
   packages=ownedPackageSources(await readPackages(),inventory);
  }
 }
 if(reviews&&(reviews.doc.version!==1||!reviews.doc.mcp||typeof reviews.doc.mcp!=='object'||Array.isArray(reviews.doc.mcp)))throw unavailable();
 const storeIO={package:packages?.package,async read(kind){
  const file=kind==='inventory'?inventory:kind==='reviews'?reviews:undefined;
  if(file===undefined)throw unavailable();
  return file?JSON.stringify(file.doc):null;
 }};
 const extensionReview={...createExtensionReview({dataDir,profile,environment,platform:'win32',storeIO}),readPluginSource:packages?.readPluginSource};
 const result=await inspectDiscoverySources({workspaceRoot:root,environment,platform:'win32',extensionReview,ordinaryInputs:{settings}});
 if(result.rows.length>100||result.rows.some(row=>!displayable(row)))throw unavailable();
 const {rows}=projectCodeRead('code.discovery.inspect',{ownerId:'',rows:result.rows});
 if(Buffer.byteLength(JSON.stringify(rows),'utf8')>500*1024)throw unavailable();
 await binding.assertCurrent();
 if(await binding.authorizeProject(root)!==root)throw unavailable();
 return {root:result.root,rows};
}
