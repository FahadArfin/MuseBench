import {imageReferences} from '../shared/code-images.mjs';
import {validateHistoryFind,literalOccurrences,historyHit} from '../shared/history-find.mjs';
import {literalIndex} from '../shared/literal-search.mjs';
import {randomUUID} from 'node:crypto';
// App-received history is independent of the bounded renderer/context window.
// This cannot recover messages discarded before migration or unseen native tools.
const CAP=1024*1024, PAGE_TEXT=12000;
const tokens=text=>[...new Set(text.toLowerCase().match(/[\p{L}\p{N}_]+/gu)??[])];
const valid=m=>m&&typeof m.id==='string'&&typeof m.text==='string'&&['user','assistant','system'].includes(m.role);
const safeImages=value=>{try{return imageReferences(value);}catch{return[];}};
const metadataFor=(m,prior={},snapshot=false)=>JSON.stringify({...prior,id:m.id,role:m.role,at:prior.at??m.at,turnId:m.turnId,outcome:m.outcome??prior.outcome,...(m.annotations!==undefined?{annotations:m.annotations}:{}),...(m.images!==undefined?{images:safeImages(m.images)}:{}),captureTruncated:snapshot?prior.captureTruncated:m.text.length>CAP});
// Pure checked arithmetic, not a revision setter or source authority.
export function nextHistoryRevision(value){
 return Number.isSafeInteger(value)&&value>=0&&value<Number.MAX_SAFE_INTEGER?value+1:null;
}
export function createHistoryStore(db){
 db.function('history_lower',{deterministic:true},text=>text.toLowerCase());
 db.exec(`CREATE TABLE IF NOT EXISTS history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS chat_history(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,message_id TEXT NOT NULL,role TEXT NOT NULL,text TEXT NOT NULL,metadata TEXT NOT NULL,UNIQUE(task_id,message_id));
 CREATE INDEX IF NOT EXISTS history_task_sequence ON chat_history(task_id,seq);
 CREATE TABLE IF NOT EXISTS history_terms(task_id TEXT NOT NULL,term TEXT NOT NULL,message_id TEXT NOT NULL,PRIMARY KEY(task_id,term,message_id));
 CREATE INDEX IF NOT EXISTS history_message_terms ON history_terms(task_id,message_id);
 CREATE TABLE IF NOT EXISTS history_images(task_id TEXT NOT NULL,message_id TEXT NOT NULL,image_id TEXT NOT NULL,PRIMARY KEY(task_id,message_id,image_id));
 CREATE INDEX IF NOT EXISTS history_image_owner ON history_images(task_id,image_id);
 CREATE TRIGGER IF NOT EXISTS history_images_delete AFTER DELETE ON chat_history BEGIN DELETE FROM history_images WHERE task_id=old.task_id AND message_id=old.message_id; END;
 CREATE TRIGGER IF NOT EXISTS history_delete AFTER DELETE ON chat_history BEGIN DELETE FROM history_terms WHERE task_id=old.task_id AND message_id=old.message_id; END;`);
 const clearImages=db.prepare('DELETE FROM history_images WHERE task_id=? AND message_id=?'),addImage=db.prepare('INSERT OR IGNORE INTO history_images VALUES(?,?,?)'),findImage=db.prepare('SELECT 1 FROM history_images WHERE task_id=? AND image_id=? LIMIT 1');
 const syncImages=(taskId,messageId,metadata)=>{clearImages.run(taskId,messageId);for(const image of safeImages(JSON.parse(metadata).images)){addImage.run(taskId,messageId,image.id);if(image.annotation?.source)addImage.run(taskId,messageId,image.annotation.source.id);}};
 const lookup=db.prepare('SELECT * FROM chat_history WHERE task_id=? AND message_id=?');
 const coverage=db.prepare('INSERT OR IGNORE INTO history_coverage VALUES(?,?)');
 const write=db.prepare('INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?) ON CONFLICT(task_id,message_id) DO UPDATE SET role=excluded.role,text=excluded.text,metadata=excluded.metadata');
 const writeMetadata=db.prepare('UPDATE chat_history SET role=?,metadata=? WHERE task_id=? AND message_id=?');
 const addTerm=db.prepare('INSERT INTO history_terms VALUES(?,?,?)');
 const removeTerm=db.prepare('DELETE FROM history_terms WHERE task_id=? AND term=? AND message_id=?');
 // Fixed-size batches bound statement count and parameter count, including legacy imports.
 const batchSize=500,readMetadata=db.prepare(`SELECT message_id,role,metadata FROM chat_history WHERE task_id=? AND message_id IN (${Array(batchSize).fill('?').join(',')})`);
 const count=db.prepare('SELECT count(*) n FROM chat_history WHERE task_id=?');
 const readPage=db.prepare('SELECT * FROM chat_history WHERE task_id=? AND seq<? ORDER BY seq DESC LIMIT ?');
 const hasOlder=db.prepare('SELECT 1 FROM chat_history WHERE task_id=? AND seq<? LIMIT 1');
 const readAfter=db.prepare('SELECT * FROM chat_history WHERE task_id=? AND seq>? ORDER BY seq ASC LIMIT ?');
 const readCoverage=db.prepare('SELECT coverage FROM history_coverage WHERE task_id=?');
 const findNewer=db.prepare("SELECT seq,message_id,metadata,text FROM chat_history WHERE task_id=? AND seq>? AND role!='system' AND instr(history_lower(text),?)>0 ORDER BY seq DESC LIMIT 1");
 // H1 is source-local only. No controller/wire/native qualification is installed.
 const observed=new Map(),frames=[];
 let storeGeneration=null,failure=null,databaseEpoch=0,dataVersion=null,dataVersionRead=null;
 const failObservation=reason=>{failure??=reason;};
 function invalidateRevisionObservations(reason){
  if(reason!=='write-outcome-unknown')throw Error('Invalid history observation failure.');
  failObservation(reason);
 }
 function sampleDataVersion(){
  let value;
  try{dataVersionRead??=db.prepare('PRAGMA data_version');value=dataVersionRead.get().data_version;}
  catch{failObservation('write-outcome-unknown');return false;}
  if(!Number.isSafeInteger(value)||value<0){failObservation('write-outcome-unknown');return false;}
  if(dataVersion===null)dataVersion=value;
  else if(value!==dataVersion){
   const next=nextHistoryRevision(databaseEpoch);
   if(next===null)failObservation('revision-exhausted');
   else{databaseEpoch=next;failObservation('external-database-change');}
   dataVersion=value;
  }
  return failure===null;
 }
 let catalogChanges;
 function catalogStamp(){
  if(failure||frames.length||!sampleDataVersion())return null;
  storeGeneration??=randomUUID();
  catalogChanges??=db.prepare('SELECT total_changes() AS changes');
  const changes=catalogChanges.get().changes;
  return Number.isSafeInteger(changes)?{storeGeneration,databaseEpoch,changes}:null;
 }
 function observeTaskRevision(taskId){
  if(typeof taskId!=='string'||!taskId.length||taskId.length>200||/[\u0000-\u001f]/.test(taskId))throw Error('Invalid history task identity.');
  storeGeneration??=randomUUID();
  const base={storeGeneration,taskId,databaseEpoch};
  if(failure)return Object.freeze({status:'unknown',...base,reason:failure});
  if(frames.length)return Object.freeze({status:'pending',...base,reason:'history-transaction-unsettled'});
  if(!observed.has(taskId)&&observed.size>=8)throw Error('History observation capacity is eight tasks.');
  if(!sampleDataVersion())return Object.freeze({status:'unknown',storeGeneration,taskId,databaseEpoch,reason:failure});
  if(!observed.has(taskId))observed.set(taskId,0);
  if(!sampleDataVersion())return Object.freeze({status:'unknown',storeGeneration,taskId,databaseEpoch,reason:failure});
  return Object.freeze({status:'current',storeGeneration,taskId,taskRevision:observed.get(taskId),databaseEpoch});
 }
 function changed(taskId){
  if(observed.has(taskId))frames.at(-1)?.changed.add(taskId);
 }
 function advanceObserved(taskId){
  if(failure||!observed.has(taskId))return;
  const next=nextHistoryRevision(observed.get(taskId));
  if(next===null)failObservation('revision-exhausted');else observed.set(taskId,next);
 }
 function ensureCoverage(taskId,value){
  const before=observed.has(taskId)?readCoverage.get(taskId)?.coverage??'app-received':null;
  const result=coverage.run(taskId,value);
  if(before!==null&&Number(result.changes)>0&&before!==value)changed(taskId);
 }
 function atomic(work){
  const frame={changed:new Set()};let entered=false,releaseAttempted=false;
  try{
   db.exec('SAVEPOINT history_write');entered=true;frames.push(frame);
   const result=work();releaseAttempted=true;db.exec('RELEASE history_write');
   const parent=frames.at(-2);
   for(const taskId of frame.changed){if(parent)parent.changed.add(taskId);else advanceObserved(taskId);}
   return result;
  }catch(error){
   if(!entered)failObservation('write-outcome-unknown');
   else{
    if(releaseAttempted)failObservation('write-outcome-unknown');
    try{db.exec('ROLLBACK TO history_write; RELEASE history_write');}
    catch(rollbackError){failObservation('write-outcome-unknown');throw rollbackError;}
   }
   throw error;
  }finally{
   if(entered){if(frames.at(-1)===frame)frames.pop();else failObservation('write-outcome-unknown');}
  }
 }
 function writeMessage(taskId,m,old){
  const text=m.text.slice(0,CAP),metadata=metadataFor(m,old?JSON.parse(old.metadata):{});
  if(old?.text===text&&old.metadata===metadata&&old.role===m.role)return;
  write.run(taskId,m.id,m.role,text,metadata);syncImages(taskId,m.id,metadata);
  if(old?.text!==text){
   const next=new Set(tokens(text)),previous=new Set(old?tokens(old.text):[]);
   for(const term of previous)if(!next.has(term))removeTerm.run(taskId,term,m.id);
   for(const term of next)if(!previous.has(term))addTerm.run(taskId,term,m.id);
  }
  changed(taskId);
  return{message_id:m.id,role:m.role,metadata};
 }
 function updateMetadata(taskId,m,old){
  const metadata=metadataFor(m,JSON.parse(old.metadata),true);
  if(metadata!==old.metadata||m.role!==old.role){writeMetadata.run(m.role,metadata,taskId,m.id);syncImages(taskId,m.id,metadata);changed(taskId);}
  return{message_id:m.id,role:m.role,metadata};
 }
 function put(taskId,m,{snapshot=false}={}){
  if(!valid(m))return;
  atomic(()=>{
   ensureCoverage(taskId,'app-received');const old=lookup.get(taskId,m.id);
   if(snapshot&&old)updateMetadata(taskId,m,old);else writeMessage(taskId,m,old);
  });
 }
 function sync(task,legacy=false){
  atomic(()=>{
   ensureCoverage(task.id,legacy?'retained-legacy':'app-received');
   const messages=(task.messages??[]).filter(valid),ids=[...new Set(messages.map(m=>m.id))],stored=new Map();
   for(let i=0;i<ids.length;i+=batchSize){const batch=ids.slice(i,i+batchSize);for(const row of readMetadata.all(task.id,...batch,...Array(batchSize-batch.length).fill(null)))stored.set(row.message_id,row);}
   // Snapshot text is only admitted for a new message. Existing canonical bodies
   // may be much longer than the display window and are never selected here.
   for(const m of messages){const old=stored.get(m.id);stored.set(m.id,old?updateMetadata(task.id,m,old):writeMessage(task.id,m));}
  });
 }
 function search(taskId,query){
  const needle=query.trim().toLowerCase();if(!needle)return null;const terms=tokens(needle);
  // The index narrows whole-token candidates; verify the exact substring. Fall
  // back for partial words and punctuation to preserve the existing search UX.
  let row=terms.length?db.prepare(`SELECT h.seq,h.message_id,h.metadata,h.text FROM chat_history h JOIN (SELECT message_id FROM history_terms WHERE task_id=? AND term IN (${terms.map(()=>'?').join(',')}) GROUP BY message_id HAVING count(*)=?) matches ON h.message_id=matches.message_id WHERE h.task_id=? AND h.role!='system' AND instr(history_lower(h.text),?)>0 ORDER BY h.seq DESC LIMIT 1`).get(taskId,...terms,terms.length,taskId,needle):null;
  // A newer partial-word match can outrank the index's whole-token candidate.
  row=findNewer.get(taskId,row?.seq??0,needle)??row;
  if(!row)return null;const offset=Math.max(0,literalIndex(row.text,needle)-50);
  return{messageId:row.message_id,snippet:row.text.slice(offset,offset+240),offset,at:JSON.parse(row.metadata).at};
 }
 function find(input){
  validateHistoryFind(input);const {taskId,query,direction,cursor}=input,forward=direction==='next';
  const coverage=readCoverage.get(taskId)?.coverage??'app-received';
  const hit=(row,match)=>historyHit({...row,captureTruncated:JSON.parse(row.metadata).captureTruncated},match);
  const selected=cursor?lookup.get(taskId,cursor.messageId):null;
  if(cursor){
   let valid=false,choice=null;
   if(selected&&selected.role!=='system')for(const match of literalOccurrences(selected.text,query)){
    if(match.offset===cursor.offset)valid=true;
    if(forward&&match.offset>cursor.offset){choice=match;break;}
    if(!forward&&match.offset<cursor.offset)choice=match;
    if(!forward&&match.offset>=cursor.offset)break;
   }
   if(!valid)throw Error('Invalid history cursor.');
   // A same-message step touches no other captured body and needs no SQL text filter.
   if(choice)return{hit:hit(selected,choice),coverage,wrapped:false};
  }
  const scan=(boundary='',sequence=[])=>{
   // The task/sequence index excludes the already-passed range before any text filtering.
   const candidates=db.prepare(`SELECT message_id,role,text,metadata FROM chat_history WHERE task_id=? ${boundary} AND role!='system' AND instr(history_lower(text),?)>0 ORDER BY seq ${forward?'ASC':'DESC'}`);
   for(const row of candidates.iterate(taskId,...sequence,query.toLowerCase())){
    let choice=null;
    for(const match of literalOccurrences(row.text,query)){choice=match;if(forward)break;}
    if(choice)return hit(row,choice);
   }
   return null;
  };
  const following=scan(cursor?`AND seq${forward?'>':'<'}?`:'',cursor?[selected.seq]:[]);
  if(following||!cursor)return{hit:following,coverage,wrapped:false};
  // Only exhausted directional ranges trigger a second scan from the wrap boundary.
  const wrapped=scan(`AND seq${forward?'<=':'>='}?`,[selected.seq]);
  return{hit:wrapped,coverage,wrapped:Boolean(wrapped)};
 }

 function page({taskId,before,after,messageId,offset=0,limit=20}={}){
  if(typeof taskId!=='string'||!Number.isInteger(limit)||limit<1||limit>50||!Number.isInteger(offset)||offset<0||offset>CAP||before!==undefined&&typeof before!=='string'||after!==undefined&&typeof after!=='string'||messageId!==undefined&&typeof messageId!=='string'||after!==undefined&&(before!==undefined||messageId!==undefined))throw Error('Invalid history request.');
  const total=count.get(taskId).n;
  let cursor=Number.MAX_SAFE_INTEGER;
  if(before!==undefined){const row=lookup.get(taskId,before);if(!row)throw Error('Invalid history cursor.');cursor=row.seq;}
  if(after!==undefined){const row=lookup.get(taskId,after);if(!row)throw Error('Invalid history cursor.');cursor=row.seq;}
  const rows=messageId?[lookup.get(taskId,messageId)].filter(Boolean):after!==undefined?readAfter.all(taskId,cursor,limit):readPage.all(taskId,cursor,limit).reverse();
  const messages=rows.map(row=>({...JSON.parse(row.metadata),text:row.text.slice(offset,offset+PAGE_TEXT),textLength:row.text.length,offset}));
  const older=rows.length&&hasOlder.get(taskId,rows[0].seq);
  return{messages,total,before:!messageId&&after===undefined&&older?rows[0].message_id:null,coverage:readCoverage.get(taskId)?.coverage??'app-received'};
 }
 return{put,sync,search,find,page,catalogStamp,observeTaskRevision,invalidateRevisionObservations,retainsImage:(taskIds,imageId)=>taskIds.some(taskId=>Boolean(findImage.get(taskId,imageId))),remove(task,id){return atomic(()=>{const result=db.prepare('DELETE FROM chat_history WHERE task_id=? AND message_id=?').run(task,id);if(Number(result.changes)>0)changed(task);return result;});},deleteTask(task){atomic(()=>{const before=observed.has(task)?readCoverage.get(task)?.coverage??'app-received':null;const result=db.prepare('DELETE FROM chat_history WHERE task_id=?').run(task);db.prepare('DELETE FROM history_coverage WHERE task_id=?').run(task);if(Number(result.changes)>0||before!==null&&before!=='app-received')changed(task);});}};
}
