import {sqliteFilePath} from '../shared/sqlite-path.mjs';
import path from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createHash,randomUUID} from 'node:crypto';
import {lstatSync} from 'node:fs';
import {CONTROLLER_TABLES,StorageError,inspectFixtureCapability,checkedFixturePath,validatePageRequest,closedRecord,MAX_RESPONSE_BYTES} from '../migration/contracts.mjs';
import {STORE_REGISTRY,REGISTRY_FINGERPRINT} from '../migration/store-registry.mjs';

// The controller and its store factories retain this one private connection.
// Factory-specific DDL and queries stay with their existing owners.
export function openControllerStorage({dataDir}){
 const connection=new DatabaseSync(sqliteFilePath(path.join(dataDir,'musebench.sqlite')));
 try{connection.exec('PRAGMA secure_delete=ON; PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS projects(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL); CREATE TABLE IF NOT EXISTS checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);');}catch(error){connection.close();throw error;}
 return{connection,close(){connection.close();}};
}

const snapshotOwners=new WeakMap(),snapshotStages=new WeakMap();
// Host-private adapter hook for a KNOWN QUIESCENT synthetic fixture only.
// Task 5 must supply the live-owner barrier before this can serve live controllers.
// The adapter retains the actual native lease; serialized receipts cannot bind it.
export function bindFixtureSnapshotOwner(fixture,nativeOwner){
 inspectFixtureCapability(fixture);
 if(!nativeOwner||['verify','createStage','snapshot','close'].some(key=>typeof nativeOwner[key]!=='function'))throw new StorageError('UNSUPPORTED');
 const state={fixture,nativeOwner,closing:false,inflight:null,closed:false,closePromise:null};
 const owner=Object.freeze({
  async createStage(){return runSnapshotOperation(state,async()=>{const nativeStage=await nativeOwner.createStage();const stage=Object.freeze({});snapshotStages.set(stage,{state,nativeStage,used:false});return stage;});},
  close(){if(state.closePromise)return state.closePromise;state.closing=true;state.closePromise=(async()=>{try{await state.inflight;}catch{}await nativeOwner.close();state.closed=true;})();return state.closePromise;},
 });
 snapshotOwners.set(owner,state);return owner;
}
function checkSnapshotOwner(state){
 if(state.closing||state.closed)throw new StorageError('STALE_OWNER');
 inspectFixtureCapability(state.fixture);
}
function runSnapshotOperation(state,operation){
 checkSnapshotOwner(state);if(state.inflight)throw new StorageError('BUSY');
 const pending=Promise.resolve().then(async()=>{await state.nativeOwner.verify();inspectFixtureCapability(state.fixture);return operation();});state.inflight=pending;
 return pending.finally(()=>{if(state.inflight===pending)state.inflight=null;});
}
export async function snapshotController(owner,request){
 try{
  closedRecord(request,['destination','signal']);const state=snapshotOwners.get(owner);if(!state)throw new StorageError('INVALID');checkSnapshotOwner(state);
  const stage=snapshotStages.get(request.destination);if(!stage||stage.state!==state||stage.used)throw new StorageError('INVALID');
  if(state.inflight)throw new StorageError('BUSY');if(request.signal?.aborted)throw new StorageError('CANCELLED');
  if(request.signal!==undefined&&!(request.signal instanceof AbortSignal))throw new StorageError('INVALID');stage.used=true;
  // No Promise.race against cancellation/timeouts: they do not settle native work.
  const receipt=await runSnapshotOperation(state,()=>{if(request.signal?.aborted)throw new StorageError('CANCELLED');return state.nativeOwner.snapshot({storeId:'controller',destination:stage.nativeStage,signal:request.signal});});
  return {...receipt,registryFingerprint:REGISTRY_FINGERPRINT,assets:[],scope:'controller-only',pendingStores:STORE_REGISTRY.filter(entry=>entry.storeId!=='controller').map(entry=>entry.storeId)};
 }catch(error){throw StorageError.from(error);}
}

const inspections=new WeakMap(),cursors=new Map();
const quote=s=>'"'+s.replaceAll('"','""')+'"';
const fileIdentity=file=>{const s=lstatSync(file,{bigint:true});return `${s.dev}:${s.ino}`;};
function sanitized(operation){try{return operation();}catch(error){throw StorageError.from(error);}}

// Read-only disposable fixture inspection does NOT initialize a controller/store,
// issue its DDL/PRAGMAs, restore tasks, or grant snapshot/write ownership.
export function openControllerInspection(capability,request){
 closedRecord(request,['storeId']);
 const entry=STORE_REGISTRY.find(s=>s.storeId===request.storeId);
 if(!entry||!['controller','work-controller','sites-controller'].includes(entry.storeId))throw new StorageError('INVALID');
 const fixture=inspectFixtureCapability(capability),file=checkedFixturePath(fixture.root,entry.relativePaths[0]);
 return sanitized(()=>{
  const connection=new DatabaseSync(sqliteFilePath(file),{readOnly:true});
  const state={connection,capability,file,identity:fileIdentity(file),storeId:entry.storeId,generation:randomUUID(),closed:false};
  const owner=Object.freeze({close(){if(!state.closed){connection.close();state.closed=true;for(const [key,value]of cursors)if(value.generation===state.generation)cursors.delete(key);}}});
  inspections.set(owner,state);return owner;
 });
}
function inspectOwner(owner){
 const state=inspections.get(owner);if(!state)throw new StorageError('INVALID');
 if(state.closed)throw new StorageError('STALE_OWNER');
 const fixture=inspectFixtureCapability(state.capability);
 checkedFixturePath(fixture.root,path.relative(fixture.root,state.file));
 if(fileIdentity(state.file)!==state.identity)throw new StorageError('STALE_OWNER');
 return state;
}
function sourceText(state,bytes){
 if(!state.textDecoder){
  const encoding=state.connection.prepare('PRAGMA encoding').get().encoding;
  if(!['UTF-8','UTF-16le','UTF-16be'].includes(encoding))throw new StorageError('UNSUPPORTED');
  // CAST AS BLOB uses the database encoding. Fatal decoding prevents Node's
  // normal sqlite TEXT conversion from silently replacing invalid sequences.
  // ignoreBOM retains an actual leading U+FEFF as source data.
  state.textDecoder=new TextDecoder(encoding,{fatal:true,ignoreBOM:true});
 }
 try{return state.textDecoder.decode(bytes);}
 catch{throw new StorageError('CORRUPT');}
}
function schema(state){
 const records=state.connection.prepare('SELECT CAST(type AS BLOB) AS type,CAST(name AS BLOB) AS name,CAST(tbl_name AS BLOB) AS tableName,CAST(sql AS BLOB) AS sql FROM sqlite_schema ORDER BY name').all();
 const objects=records.map(record=>({
  type:sourceText(state,record.type),
  name:sourceText(state,record.name),
  tableName:sourceText(state,record.tableName),
  sql:record.sql===null?null:sourceText(state,record.sql),
 }));
 if(objects.length>4096||Buffer.byteLength(JSON.stringify(objects))>MAX_RESPONSE_BYTES)throw new StorageError('INVALID');
 const ddlFingerprint=createHash('sha256').update(JSON.stringify(objects)).digest('hex');
 return {objects,ddlFingerprint};
}
export function inventoryController(owner){return sanitized(()=>{
 const state=inspectOwner(owner),{objects,ddlFingerprint}=schema(state),tables=[];
 const unsupportedObjects=objects.filter(o=>!CONTROLLER_TABLES.includes(o.tableName)&&o.tableName!=='sqlite_sequence').map(o=>o.name);
 for(const object of objects.filter(o=>o.type==='table')){
  // Never execute a virtual table module while inventorying unrecognized schema.
  if(/^CREATE\s+VIRTUAL\s+TABLE/i.test(object.sql??'')){if(!unsupportedObjects.includes(object.name))unsupportedObjects.push(object.name);continue;}
  const stmt=state.connection.prepare(`SELECT count(*) AS n FROM ${quote(object.name)}`);stmt.setReadBigInts(true);
  tables.push({name:object.name,rowCount:stmt.get().n.toString()});
 }
 const result={schemaVersion:1,storeId:state.storeId,sqliteVersion:state.connection.prepare('SELECT sqlite_version() AS version').get().version,journalMode:state.connection.prepare('PRAGMA journal_mode').get().journal_mode,userVersion:state.connection.prepare('PRAGMA user_version').get().user_version,ddlFingerprint,objects,tables,unsupportedObjects};
 if(Buffer.byteLength(JSON.stringify(result))>MAX_RESPONSE_BYTES)throw new StorageError('INVALID');
 return result;
});}
function cell(state,type,value){
 switch(type){case 'null':return {type:'null'};case 'integer':return {type,value:value.toString()};case 'real':if(!Number.isFinite(value))throw new StorageError('INVALID');return {type,value};case 'text':return {type,value:sourceText(state,value)};case 'blob':return {type,value:Buffer.from(value).toString('base64')};default:throw new StorageError('INVALID');}
}
export function readTablePage(owner,request){
 validatePageRequest(request);
 return sanitized(()=>{
  const state=inspectOwner(owner),{objects,ddlFingerprint}=schema(state),{table,limit,cursor}=request;
  const object=objects.find(o=>o.type==='table'&&o.name===table);
  if(!object||/^CREATE\s+VIRTUAL\s+TABLE/i.test(object.sql??''))throw new StorageError('UNSUPPORTED');
  const dataVersion=state.connection.prepare('PRAGMA data_version').get().data_version;
  let offset=0;
  if(cursor!==null){const bound=cursors.get(cursor);if(!bound||bound.generation!==state.generation||bound.ddlFingerprint!==ddlFingerprint||bound.dataVersion!==dataVersion)throw new StorageError('STALE_OWNER');if(bound.table!==table)throw new StorageError('INVALID');offset=bound.offset;}
  const columns=state.connection.prepare(`PRAGMA table_xinfo(${quote(table)})`).all().filter(c=>c.hidden!==1);
  if(!columns.length||columns.length>512)throw new StorageError('UNSUPPORTED');
  const withoutRowid=state.connection.prepare('PRAGMA table_list').all().find(t=>t.name===table&&t.schema==='main')?.wr===1;
  const rowidName=['_rowid_','rowid','oid'].find(n=>!columns.some(c=>c.name.toLowerCase()===n));
  if(!withoutRowid&&!rowidName)throw new StorageError('UNSUPPORTED');
  const rowid=withoutRowid?'NULL':quote(rowidName),order=withoutRowid?columns.filter(c=>c.pk).sort((a,b)=>a.pk-b.pk).map(c=>quote(c.name)).join(','):rowid;
  if(!order)throw new StorageError('UNSUPPORTED');
  const rawSize=columns.map(c=>`coalesce(length(CAST(${quote(c.name)} AS BLOB)),0)`).join('+');
  const oversized=`(${rawSize})>${MAX_RESPONSE_BYTES}`;
  const projection=columns.map((c,i)=>`typeof(${quote(c.name)}) AS t${i},CASE WHEN ${oversized} THEN NULL WHEN typeof(${quote(c.name)})='text' THEN CAST(${quote(c.name)} AS BLOB) ELSE ${quote(c.name)} END AS c${i}`).join(',');
  const statement=state.connection.prepare(`SELECT ${rowid} AS rid,${oversized} AS oversized,${projection} FROM ${quote(table)} ORDER BY ${order} LIMIT ? OFFSET ?`);
  statement.setReadBigInts(true);
  const rows=[];let more=false;const token=randomUUID();
  for(const raw of statement.iterate(limit+1,offset)){
   if(rows.length===limit){more=true;break;}
   if(raw.oversized===1n)throw new StorageError('INVALID');
   const row={rowid:raw.rid===null?null:raw.rid.toString(),values:columns.map((_,i)=>cell(state,raw[`t${i}`],raw[`c${i}`]))};
   if(Buffer.byteLength(JSON.stringify({rows:[row],nextCursor:token}))>MAX_RESPONSE_BYTES)throw new StorageError('INVALID');
   if(Buffer.byteLength(JSON.stringify({rows:[...rows,row],nextCursor:token}))>MAX_RESPONSE_BYTES){more=true;break;}
   rows.push(row);
  }
  if(more){if(cursors.size>=4096)cursors.delete(cursors.keys().next().value);cursors.set(token,{generation:state.generation,ddlFingerprint,dataVersion,table,offset:offset+rows.length});}
  return {rows,nextCursor:more?token:null};
 });
}
