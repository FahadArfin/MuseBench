import path from 'node:path';
import {lstatSync, realpathSync, readFileSync} from 'node:fs';
import {randomUUID, createHash} from 'node:crypto';

export const MAX_PAGE_ROWS=200, MAX_RESPONSE_BYTES=1024*1024, MAX_CURSOR_BYTES=1024;
export const CONTROLLER_TABLES=Object.freeze(['app','projects','tasks','baselines','checkpoints','restore_operations','chat_history','history_coverage','history_terms','history_images','code_drafts','saved_prompts','captured_outputs','execution_receipts','activity_inbox','analytics_chats','analytics_events','run_changes','imported_chats','code_schedules']);
export const STORE_IDS=Object.freeze(['controller','work-controller','sites-controller','spaces-hub','work-documents','work-assets','work-journals','work-jobs','source-objects','code-images','sites-library','sites-bundles','finance','browser-login','code-billing','discovery-oauth','spaces-connections','sites-hosting','mobile-pairing','native-control','preferences','external-references','other-preserved']);
const ERROR_CODES=new Set(['INVALID','PATH_UNSAFE','BUSY','STALE_OWNER','UNSUPPORTED','CORRUPT','CONFLICT','CANCELLED','UNKNOWN','IO']);
const FILESYSTEM_CODES=new Set(['EACCES','EPERM','ENOENT','EIO','ENOSPC','EROFS','EMFILE','ENFILE','EBUSY','EAGAIN','EEXIST','ENOTDIR','EISDIR']);
const diagnostics=new WeakMap();
export class StorageError extends Error {
 constructor(code){
  const safeCode=ERROR_CODES.has(code)?code:'UNKNOWN';
  super(`Storage ${safeCode.toLowerCase().replaceAll('_',' ')}.`);
  this.name='StorageError';
  this.code=safeCode;
 }
 static from(error){
  if(error instanceof StorageError)return error;
  const diagnostic={};
  if(error?.code==='ERR_SQLITE_ERROR'||FILESYSTEM_CODES.has(error?.code))diagnostic.code=error.code;
  if(error?.code==='ERR_SQLITE_ERROR'&&Number.isInteger(error.errcode)&&error.errcode>=0&&error.errcode<=65535)diagnostic.errcode=error.errcode;
  const sqliteCode=diagnostic.errcode===undefined?null:diagnostic.errcode&255;
  let code='CORRUPT';
  if(ERROR_CODES.has(error?.code))code=error.code;
  else if(sqliteCode===5||sqliteCode===6||['EBUSY','EAGAIN'].includes(diagnostic.code))code='BUSY';
  else if([3,8,10,13,14].includes(sqliteCode)||FILESYSTEM_CODES.has(diagnostic.code))code='IO';
  const sanitized=new StorageError(code);
  diagnostics.set(sanitized,Object.freeze(diagnostic));
  return sanitized;
 }
}
// Host-private bounded diagnostic metadata. Never includes source messages,
// paths, rows, stack/cause objects, or fields on the public error envelope.
export function storageDiagnostic(error){return {...diagnostics.get(error)};}
export function invalid(){throw new StorageError('INVALID');}
export function closedRecord(value,keys){if(!value||typeof value!=='object'||Array.isArray(value)||Object.keys(value).length!==keys.length||keys.some(k=>!Object.hasOwn(value,k)))invalid();}
export function validatePageRequest(value){
 closedRecord(value,['table','cursor','limit']);
 if(!CONTROLLER_TABLES.includes(value.table)||!Number.isInteger(value.limit)||value.limit<1||value.limit>MAX_PAGE_ROWS||!(value.cursor===null||typeof value.cursor==='string'&&value.cursor.length>0&&Buffer.byteLength(value.cursor)<=MAX_CURSOR_BYTES))invalid();
 return value;
}
export function assertInventorySupported(inventory){
 // This is a necessary readiness check, never sufficient schema compatibility proof.
 if(inventory.unsupportedObjects.length)throw new StorageError('UNSUPPORTED');
}
const fixtures=new WeakMap();
export const FIXTURE_MARKER='migration-fixture.json';
const PURPOSE='MuseBench disposable storage migration fixture';
const identity=s=>`${s.dev}:${s.ino}`;
export function checkedFixturePath(root,relative=''){
 if(relative&&(path.isAbsolute(relative)||relative.split(/[\\/]/).some(p=>!p||p==='.'||p==='..'||p.includes(':'))))throw new StorageError('PATH_UNSAFE');
 const target=path.join(root,relative), parsed=path.parse(target);
 let current=parsed.root;
 try{
  for(const part of target.slice(parsed.root.length).split(path.sep).filter(Boolean)){
   current=path.join(current,part);const s=lstatSync(current,{bigint:true});
   if(s.isSymbolicLink()||(!s.isDirectory()&&!s.isFile())||s.isFile()&&s.nlink!==1n)throw new StorageError('PATH_UNSAFE');
  }
  if(realpathSync(target).toLowerCase()!==path.resolve(target).toLowerCase())throw new StorageError('PATH_UNSAFE');
  return target;
 }catch{throw new StorageError('PATH_UNSAFE');}
}
function marker(root){
 const file=checkedFixturePath(root,FIXTURE_MARKER),s=lstatSync(file);
 if(!s.isFile()||s.size>1024)invalid();
 const bytes=readFileSync(file);let value;
 try{value=JSON.parse(bytes);}catch{invalid();}
 closedRecord(value,['schemaVersion','purpose']);
 if(value.schemaVersion!==1||value.purpose!==PURPOSE)invalid();
 return createHash('sha256').update(bytes).digest('hex');
}
export function openMigrationFixture(absoluteRoot){
 if(typeof absoluteRoot!=='string'||!path.isAbsolute(absoluteRoot))invalid();
 const root=path.resolve(absoluteRoot);
 // Reject known production locations before inspecting a marker or any content.
 const forbidden=[process.env.APPDATA&&path.join(process.env.APPDATA,'MuseBench'),process.env.LOCALAPPDATA&&path.join(process.env.LOCALAPPDATA,'MuseBench')].filter(Boolean);
 if(forbidden.some(p=>root.toLowerCase()===p.toLowerCase()||root.toLowerCase().startsWith(p.toLowerCase()+path.sep)))throw new StorageError('PATH_UNSAFE');
 checkedFixturePath(root);const s=lstatSync(root,{bigint:true});if(!s.isDirectory())throw new StorageError('PATH_UNSAFE');
 const handle=Object.freeze({fixtureId:randomUUID()});
 fixtures.set(handle,{root,rootIdentity:identity(s),marker:marker(root),fixtureId:handle.fixtureId});return handle;
}
// Host-private only. Neither this capability nor its descriptive fixtureId is an OS lease.
export function inspectFixtureCapability(handle){
 const state=fixtures.get(handle);if(!state)invalid();
 try{checkedFixturePath(state.root);if(identity(lstatSync(state.root,{bigint:true}))!==state.rootIdentity||marker(state.root)!==state.marker)throw new Error();}
 catch{throw new StorageError('PATH_UNSAFE');}
 return {...state};
}
