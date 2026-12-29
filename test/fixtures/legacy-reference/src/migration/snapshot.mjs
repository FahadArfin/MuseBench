import {sqliteFilePath} from '../shared/sqlite-path.mjs';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {readFile,stat} from 'node:fs/promises';
import {DatabaseSync} from 'node:sqlite';
import {inspectFixtureCapability,checkedFixturePath,StorageError} from './contracts.mjs';
import {STORE_REGISTRY,REGISTRY_FINGERPRINT,classifySnapshotPath} from './store-registry.mjs';
import {claimNativeSnapshot} from './storage-facade.mjs';
import {isProfileQuiescence} from './quiescence.mjs';
import {validateWorkDocument,readWorkDocumentValue} from '../shared/work-documents.mjs';
import {createSourceSnapshots} from '../controller/source-snapshots.mjs';
import {createImageStore} from '../controller/code-images.mjs';
import {createWorkAssetStore} from '../work/assets.mjs';
import {validateBundle} from '../sites/files.mjs';
import {readSavedSites} from '../sites/index.mjs';
import {readSavedSiteMappings} from '../sites/generator.mjs';
import {validateBrandKit} from '../shared/work-brands.mjs';
import {readWorkManifest,WORK_MANIFEST_MAX_BYTES} from '../work/index.mjs';
import {validateProviderJournal} from './provider-journal.mjs';
import {parseMetaChatPinStorage} from '../../electron/meta-chat-pins.mjs';
import {normalizeMetaChatRows} from '../../electron/meta-chat-history.mjs';
import {createWorkConversionReportStore,WORK_CONVERSION_REPORT_LIMITS} from '../work/conversion-reports.mjs';

const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const fail=code=>{throw new StorageError(code);};
const normalized=p=>path.resolve(p.replace(/^\\\\\?\\/,''));
const UUID=/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const record=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const digestId=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
function stagePath(manifest,fixture,relative=''){
 const {root}=inspectFixtureCapability(fixture),directory=normalized(manifest.stageDirectory),rel=path.relative(root,directory);
 if(!rel.startsWith('stages'+path.sep)||rel.split(path.sep).length!==2)fail('PATH_UNSAFE');
 return checkedFixturePath(root,path.join(rel,relative));
}
async function json(file,max=20*1024*1024){const s=await stat(file);if(!s.isFile()||s.size>max)fail('INVALID');const bytes=await readFile(file);const text=new TextDecoder('utf-8',{fatal:true}).decode(bytes);return JSON.parse(text);}
async function hashFile(file,bytes){let n=0;const hash=createHash('sha256');for await(const chunk of createReadStream(file,{highWaterMark:65536})){n+=chunk.length;if(n>bytes)fail('CORRUPT');hash.update(chunk);}if(n!==bytes)fail('CORRUPT');return hash.digest('hex');}

// The hub keeps revoked members and prunes old revisions, so neither active
// authors nor a contiguous revision history is required. Foreign keys alone do
// not enforce that an author or owner setup belongs to the same space.
function validateSpacesReferences(file){
 const db=new DatabaseSync(sqliteFilePath(file),{readOnly:true});
 try{
  db.exec('PRAGMA query_only=ON;PRAGMA trusted_schema=OFF');
  if(db.prepare('PRAGMA foreign_key_check').get())fail('CORRUPT');
  const checks=[
   `SELECT 1 FROM owner_setups s JOIN members m ON m.id=s.member_id WHERE m.space_id<>s.space_id OR m.role<>'owner' LIMIT 1`,
   `SELECT 1 FROM pages p JOIN members m ON m.id=p.updated_by WHERE m.space_id<>p.space_id OR typeof(p.revision)<>'integer' OR p.revision<1 LIMIT 1`,
   `SELECT 1 FROM revisions r JOIN pages p ON p.id=r.page_id JOIN members m ON m.id=r.by WHERE m.space_id<>p.space_id OR typeof(r.revision)<>'integer' OR r.revision<1 OR r.revision>p.revision LIMIT 1`,
   `SELECT 1 FROM comments c JOIN pages p ON p.id=c.page_id JOIN members m ON m.id=c.by WHERE m.space_id<>p.space_id LIMIT 1`,
  ];
  for(const sql of checks)if(db.prepare(sql).get())fail('CORRUPT');
 }finally{db.close();}
}

async function validateReferences(manifest,fixture){
 const references={workRevisions:0,workAssets:0,sourceObjects:0,codeImages:0,siteBundles:0,externalRoots:[]},issues=[];
 const portableCode=manifest.scope===PORTABLE_CODE_SCOPE,objects=new Set(),imageFiles=new Set();
 const files=new Map(manifest.assets.map(a=>[a.path,a]));
 const fileFor=relative=>{const entry=files.get(relative);if(!entry)fail('CORRUPT');return stagePath(manifest,fixture,entry.destination);};
 // Cache association exists only for a current manifest item; extra cached
 // files and interrupted conversion reports can legitimately be orphaned.
 const workItems=new Map(),workManifest=files.get('work/manifest.json');
 if(workManifest)try{const value=await json(fileFor(workManifest.path),8*1024*1024);if(Array.isArray(value.items)&&value.items.length<=200)for(const row of value.items)if(typeof row?.item?.id==='string')workItems.set(row.item.id,row.item);}catch{/* The manifest branch below reports malformed data. */}
 const seenDocs=new Set();
 async function document(value,owner){
  const doc=validateWorkDocument(value);for(const asset of doc.assets){
   const key=owner+'\0'+asset.id+'\0'+asset.hash;if(seenDocs.has(key))continue;seenDocs.add(key);
   const store=createWorkAssetStore({rootDir:stagePath(manifest,fixture,'data/work/studio/assets')});
   await store.resolve({itemId:owner,assetId:asset.id,hash:asset.hash});references.workAssets++;
  }return doc;
 }
 for(const entry of manifest.assets){
  if(entry.storeId==='work-documents'&&/\/revisions(?:\.previous)?\.json$/.test(entry.path)){
   try{const pointer=await json(fileFor(entry.path),2*1024*1024),base=path.posix.dirname(entry.path);
    if(pointer.version!==1||typeof pointer.itemId!=='string'||!pointer.itemId.trim()||pointer.itemId.length>512||pointer.itemId.includes('\0')||!Array.isArray(pointer.history)||!pointer.history.length||pointer.history.length>10000||pointer.head!==pointer.history.at(-1).revision||path.posix.basename(base)!==sha(pointer.itemId))fail('CORRUPT');
    let prior=-1;for(const ref of pointer.history){if(!Number.isSafeInteger(ref.revision)||ref.revision<=prior||!/^r\d+-[a-f0-9]{64}\.json$/.test(ref.file)||ref.file!==`r${ref.revision}-${ref.hash}.json`||!Number.isSafeInteger(ref.bytes)||ref.bytes<1||ref.bytes>16*1024*1024||!['user','muse','import','restore'].includes(ref.origin)||typeof ref.title!=='string'||ref.title.length>2000||ref.name!==undefined&&(typeof ref.name!=='string'||!ref.name.trim()||ref.name.length>120)||!Number.isFinite(Date.parse(ref.createdAt)))fail('CORRUPT');prior=ref.revision;
     const snapshot=`${base}/snapshots/${ref.file}`,asset=files.get(snapshot);if(!asset||asset.sha256!==ref.hash||asset.bytes!==ref.bytes)fail('CORRUPT');
     const doc=await document(await json(fileFor(snapshot),16*1024*1024),pointer.itemId);if(doc.id!==pointer.itemId||doc.revision!==ref.revision)fail('CORRUPT');references.workRevisions++;
    }
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.storeId==='work-documents'&&entry.path.endsWith('/work-document.json')){
   try{const value=await json(fileFor(entry.path));await document(value,value.id);}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path.startsWith('work/artifacts/')&&entry.path.endsWith('.json')){
   try{const value=await json(fileFor(entry.path),512*1024),artifact=readWorkDocumentValue(value),match=/^work\/artifacts\/([^/]+)\.json$/.exec(entry.path),item=match&&workItems.get(match[1]);
    // Studio documents do not hydrate the legacy cache. Unknown/orphan files
    // remain independently validated as before, without inventing an owner.
    if(item&&item.documentVersion===undefined&&(artifact.version!==1||artifact.kind!==item.kind))fail('CORRUPT');
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(/^work\/studio\/conversion-reports\/[a-f0-9]{64}\.json$/.test(entry.path)){
   try{const value=await json(fileFor(entry.path),WORK_CONVERSION_REPORT_LIMITS.maxBytes+1024);
    if(typeof value?.itemId!=='string'||entry.path!==`work/studio/conversion-reports/${sha(value.itemId)}.json`)fail('CORRUPT');
    // Use the retained store's read-only parser and identity checks. It does
    // not initialize directories, inspect source histories, or write files.
    const store=createWorkConversionReportStore({rootDir:stagePath(manifest,fixture,'data/work/studio/conversion-reports')}),report=await store.read(value.itemId),item=workItems.get(value.itemId);
    if(!report||item&&item.documentVersion!==2)fail('CORRUPT');
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='work/manifest.json'){
   try{
    const saved=await json(fileFor(entry.path),WORK_MANIFEST_MAX_BYTES);
    for(const {item} of readWorkManifest(saved).values()){
     if(item.documentVersion===undefined)continue;
     const pointer=await json(fileFor(`work/documents/${sha(item.id)}/revisions.json`));
     if(pointer.itemId!==item.id||pointer.head!==item.documentRevision)fail('CORRUPT');
    }
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.storeId==='work-assets'&&entry.path.endsWith('/assets/catalog.json')){
   try{const value=await json(fileFor(entry.path),8*1024*1024),itemId=entry.path.split('/').at(-3);if(value.version!==1||!Array.isArray(value.assets)||!Array.isArray(value.history??[])||value.assets.length>4096||(value.history??[]).length>4096)fail('CORRUPT');const store=createWorkAssetStore({rootDir:stagePath(manifest,fixture,'data/work/studio/assets')});for(const asset of [...value.assets,...(value.history??[])])await store.resolve({itemId,assetId:asset.id,hash:asset.hash});}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.storeId==='source-objects'&&entry.path.includes('source-objects/')){
   const id=entry.path.split('/').at(-1);if(!/^[a-f0-9]{64}$/.test(id)||id!==entry.sha256)issues.push('CORRUPT:'+entry.path);
  }else if(entry.storeId==='work-jobs'){
   try{const job=await json(fileFor(entry.path));if(!UUID.test(job.id??'')||!entry.path.endsWith('/'+job.id+'.json')||!['queued','completed','failed','cancelled','interrupted'].includes(job.state)||!['png','jpg','jpeg','webp','svg','pdf','pptx','docx','mp4','gif','srt','vtt','html','json','md','csv','zip'].includes(job.format)||job.uncertainOutcome||job.persistenceError)fail('CORRUPT');const doc=await document(job.document,job.itemId);if(doc.id!==job.itemId||doc.revision!==job.revision)fail('CORRUPT');if(typeof job.destinationPath==='string'&&path.isAbsolute(job.destinationPath))references.externalRoots.push(job.destinationPath);}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='meta-chat-pins.json'){
   try{if(entry.bytes>2000000)fail('CORRUPT');const bytes=await readFile(fileFor(entry.path)),header=JSON.parse(bytes.toString('utf8'));if(Number.isSafeInteger(header?.version)&&header.version>1)fail('UNSUPPORTED');const pins=parseMetaChatPinStorage(bytes);
    // Exercise the retained reader's owner-bound ID and path normalization,
    // including older rows it intentionally hides, without contacting a service.
    for(const [owner,rows] of Object.entries(pins.accounts))normalizeMetaChatRows(rows,owner);
   }catch(error){issues.push((error?.code==='UNSUPPORTED'?'UNSUPPORTED:':'CORRUPT:')+entry.path);}
  }else if(entry.path==='work/studio/brands/brand-kits.json'){
   try{const value=await json(fileFor(entry.path));if(value.version!==1||!Array.isArray(value.kits))fail('CORRUPT');value.kits.forEach(validateBrandKit);}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='work/studio/templates/templates.json'){
   try{const value=await json(fileFor(entry.path));if(value.version!==1||!Array.isArray(value.templates)||!Array.isArray(value.favorites))fail('CORRUPT');for(const template of value.templates)await document(template.document,template.document?.id);}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.storeId==='sites-bundles'){
   try{const value=await json(fileFor(entry.path),38*1024*1024),validated=validateBundle(value);if(value.hash!==validated.hash||!entry.path.endsWith('-'+validated.hash+'.json'))fail('CORRUPT');references.siteBundles++;}catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='sites/library.json'){
   try{
    const sites=readSavedSites(await json(fileFor(entry.path),4*1024*1024));
    for(const {item,versions,pending} of sites.values()){
     if(pending||item.status==='unknown')issues.push('UNSUPPORTED:'+entry.path);
     const ids=new Set(),numbers=new Set();
     for(const version of versions){
      if(ids.has(version.id)||numbers.has(version.number))fail('CORRUPT');
      ids.add(version.id);numbers.add(version.number);
     }
     if(item.liveVersionId!=null&&!ids.has(item.liveVersionId))fail('CORRUPT');
     for(const hash of [item.draftHash,...versions.map(version=>version.hash)])fileFor(`sites/bundles/${item.id}-${hash}.json`);
    }
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='sites/generation/manifest.json'){
   try{
    const mappings=readSavedSiteMappings(await json(fileFor(entry.path),8*1024*1024));
    if(mappings.size){
     const sites=readSavedSites(await json(fileFor('sites/library.json'),4*1024*1024));
     const db=new DatabaseSync(sqliteFilePath(fileFor('sites/generation/controller/musebench.sqlite')),{readOnly:true});
     try{
      db.exec('PRAGMA query_only=ON;PRAGMA trusted_schema=OFF');
      const project=db.prepare('SELECT 1 FROM projects WHERE id=?');
      const task=db.prepare("SELECT json_extract(json,'$.projectId') AS projectId FROM tasks WHERE id=?");
      for(const mapping of mappings.values()){
       if(!sites.has(mapping.siteId)||!project.get(mapping.projectId)||task.get(mapping.taskId)?.projectId!==mapping.projectId)fail('CORRUPT');
      }
     }finally{db.close();}
    }
   }catch{issues.push('CORRUPT:'+entry.path);}
  }else if(entry.path==='work/studio/provider-jobs.json'){
   references.workProviderJobs=0;references.workProviderOutputs=0;
   try{
    const result=await validateProviderJournal({entry,files,fileFor,readJson:json,assetRoot:()=>stagePath(manifest,fixture,'data/work/studio/assets')});
    references.workProviderJobs=result.jobs;references.workProviderOutputs=result.outputs;
   }catch(error){issues.push((error?.code==='UNSUPPORTED'?'UNSUPPORTED:':'CORRUPT:')+entry.path);}
  }else if(entry.storeId==='work-journals'){
   // Reserved journal formats have no retained reader and remain unqualified.
   issues.push('UNSUPPORTED:'+entry.path);
  }else if(entry.kind==='encrypted'){
   // In particular Finance corruption may not be waived as reauthentication.
   issues.push('UNSUPPORTED:'+entry.storeId);
  }
 }
 // Actual retained source-object and screenshot validators inspect references in
 // database JSON. External project/worktree roots are recorded, never traversed.
 for(const database of manifest.dbs){
  if(database.storeId==='spaces-hub'){const relative=STORE_REGISTRY.find(s=>s.storeId==='spaces-hub').relativePaths[0];try{validateSpacesReferences(fileFor(relative));}catch{issues.push('CORRUPT:'+relative);}continue;}
  const registry=STORE_REGISTRY.find(s=>s.storeId===database.storeId),relative=registry.relativePaths[0],base=path.posix.dirname(relative)==='.'?'':path.posix.dirname(relative)+'/',db=new DatabaseSync(sqliteFilePath(fileFor(relative)),{readOnly:true});
  const source=createSourceSnapshots({directory:path.join(stagePath(manifest,fixture,'data'),base,'source-objects')});
  const images=createImageStore(path.join(stagePath(manifest,fixture,'data'),base));
  const qualifiedDescriptors=new WeakSet();let descriptorCount=0;
  async function descriptor(file){
   // Match the retained controller collector's descriptor contract before the
   // content reader sees it. Missing/nonboolean binary is never an empty walk.
   if(!record(file)||!digestId(file.hash)||typeof file.binary!=='boolean'||file.size!==undefined&&(!Number.isSafeInteger(file.size)||file.size<0)||file.text!==undefined&&typeof file.text!=='string'||!file.binary&&file.object===undefined&&typeof file.text!=='string')fail('CORRUPT');
   if(file.object!==undefined&&(file.binary||!digestId(file.object)||file.object!==file.hash))fail('CORRUPT');
   if(qualifiedDescriptors.has(file))return;if(++descriptorCount>1000000)fail('INVALID');
   if(file.object!==undefined){const relative=base+'source-objects/'+file.object,entry=files.get(relative);if(!entry||entry.destination!=='data/'+relative||entry.sha256!==file.hash||file.size!==undefined&&entry.bytes!==file.size)fail('CORRUPT');fileFor(relative);}
   if(!file.binary){await source.verify(file);if(file.object!==undefined){references.sourceObjects++;if(portableCode)objects.add(file.object);}}
   qualifiedDescriptors.add(file);
  }
  async function sourceManifest(value,revision){
   if(!record(value)||Object.keys(value).length>100000)fail('CORRUPT');
   for(const file of Object.values(value))await descriptor(file);
   if(revision!==undefined&&(!digestId(revision)||sha(Object.keys(value).sort().map(name=>`${name}\0${value[name].hash}\0`).join(''))!==revision))fail('CORRUPT');
  }
  async function runManifest(value,row){
   if(!record(value)||value.taskId!==row.task_id||value.runId!==row.run_id||!['pending','complete','unavailable'].includes(value.status))fail('CORRUPT');
   if(value.status==='pending'){await sourceManifest(value.baseline);return;}
   if(value.status!=='complete')return;
   if(!Array.isArray(value.files)||value.files.length>100||!digestId(value.revision))fail('CORRUPT');
   if(Object.hasOwn(value,'beforeFiles')||Object.hasOwn(value,'afterFiles')){
    await sourceManifest(value.beforeFiles);await sourceManifest(value.afterFiles);
    const names=[...new Set([...Object.keys(value.beforeFiles),...Object.keys(value.afterFiles)])].sort().filter(name=>value.beforeFiles[name]?.hash!==value.afterFiles[name]?.hash);
    if(sha(JSON.stringify(names.map(name=>[name,value.beforeFiles[name]?.hash??null,value.afterFiles[name]?.hash??null])))!==value.revision)fail('CORRUPT');
    for(const file of value.files)if(!record(file)||!names.includes(file.path)||file.beforeHash!==(value.beforeFiles[file.path]?.hash??null)||file.afterHash!==(value.afterFiles[file.path]?.hash??null))fail('CORRUPT');
   }else{
    // Older captures retain inline diffs rather than before/after manifests.
    // Qualify only a complete retained diff set; absent omitted hashes cannot
    // be reconstructed from unrelated current workspace files.
    if(value.omittedFiles!==undefined&&value.omittedFiles!==0)fail('CORRUPT');const pairs=new Map();
    for(const file of value.files){if(!record(file)||typeof file.path!=='string'||pairs.has(file.path)||typeof file.binary!=='boolean')fail('CORRUPT');
     for(const side of ['before','after']){const hash=file[side+'Hash'];if(hash!==null&&!digestId(hash))fail('CORRUPT');if(hash&&!file.binary&&!file.omitted)await descriptor({hash,binary:false,text:file[side]});}
     pairs.set(file.path,[file.path,file.beforeHash,file.afterHash]);}
    if(sha(JSON.stringify([...pairs].sort(([a],[b])=>a<b?-1:a>b?1:0).map(([,pair])=>pair)))!==value.revision)fail('CORRUPT');
   }
  }
  async function visit(value,projectId,depth=0){
   if(depth>64)fail('INVALID');if(!value||typeof value!=='object')return;
   if(typeof value.root==='string'&&path.isAbsolute(value.root))references.externalRoots.push(value.root);
   if(Object.hasOwn(value,'files')&&!Array.isArray(value.files)&&digestId(value.revision))await sourceManifest(value.files,value.revision);
   if(Object.hasOwn(value,'object')||value.hash!==undefined&&value.binary===false)await descriptor(value);
   if(Array.isArray(value.images)&&value.images.length){
    if(!projectId)fail('CORRUPT');
    for(const group of [value.images,...value.images.filter(ref=>ref.annotation?.source).map(ref=>[ref.annotation.source])]){
     const paths=await images.resolve(projectId,group);references.codeImages+=group.length;
     if(portableCode)for(const file of paths)imageFiles.add(file);
    }
   }
   for(const child of Object.values(value))if(child&&typeof child==='object')await visit(child,projectId,depth+1);
  }
  try{db.exec('PRAGMA query_only=ON;PRAGMA trusted_schema=OFF');
   const taskProjects=new Map(),taskStatement=db.prepare('SELECT json FROM tasks WHERE id=?');
   const projectForTask=taskId=>{if(typeof taskId!=='string')return undefined;if(!taskProjects.has(taskId)){if(taskProjects.size>=100000)fail('INVALID');const row=taskStatement.get(taskId);if(row&&Buffer.byteLength(row.json)>16*1024*1024)fail('INVALID');taskProjects.set(taskId,row?JSON.parse(row.json)?.projectId:undefined);}return taskProjects.get(taskId);};
   for(const table of ['app','projects','tasks','baselines','checkpoints','restore_operations','run_changes','code_drafts','saved_prompts','chat_history']){
    if(!db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?").get(table))continue;
    // Closed table list; row JSON and parameters never become SQL.
    // Never retain a Node SQLite iterator over an await: temporary statements
    // may be finalized by GC while native iteration still owns the current row.
    const statement=db.prepare(`SELECT rowid AS migration_rowid,* FROM ${table} WHERE rowid>=? ORDER BY rowid LIMIT 1`),requiredRecord=['baselines','checkpoints','restore_operations','tasks','app','run_changes'].includes(table);statement.setReadBigInts(true);let cursor=-9223372036854775808n,count=0;
    while(cursor<=9223372036854775807n){const row=statement.get(cursor);if(!row)break;cursor=row.migration_rowid+1n;if(++count>100000)fail('INVALID');const raw=table==='chat_history'?row.metadata:row.json;if(typeof raw!=='string'){if(requiredRecord)fail('CORRUPT');continue;}if(Buffer.byteLength(raw)>16*1024*1024)fail('INVALID');const value=JSON.parse(raw);
     if(requiredRecord&&!record(value))fail('CORRUPT');
     if(table==='app'){
      // Old app rows embed drafts keyed by owner; even current rows mirror
      // them. The enclosing app has no project ID of its own.
      const {drafts,tasks,task,...rest}=value;
      await visit(rest);
      if(drafts!==undefined&&!record(drafts)||tasks!==undefined&&!Array.isArray(tasks))fail('CORRUPT');
      for(const [key,draft] of Object.entries(drafts??{})){
       const [project,taskId]=key.split(':');
       await visit(draft,taskId==='new'?project:projectForTask(taskId));
      }
      for(const row of [...(tasks??[]),task])if(row)await visit(row,projectForTask(row.id));
      continue;
     }
     if(table==='baselines'){await sourceManifest(value,row.revision);continue;}
     if(table==='checkpoints'){if(value.revision!==undefined&&value.revision!==row.revision)fail('CORRUPT');await sourceManifest(value.files,row.revision);continue;}
     if(table==='restore_operations'){await sourceManifest(value.before);await sourceManifest(value.after);continue;}
     if(table==='run_changes')await runManifest(value,row);
     const key=row.draft_key??row.owner_key,projectId=table==='projects'?row.id:value?.projectId??projectForTask(row.task_id)??(typeof key==='string'?key.split(':')[0]:undefined);await visit(value,projectId);}
   }
   for(const entry of manifest.assets.filter(a=>a.path.startsWith(base+'file-reviews/')&&a.path.endsWith('.json')))await visit(await json(fileFor(entry.path)),undefined);
  }catch{issues.push('CORRUPT:'+relative);}finally{db.close();await source.close();}
 }
 // The portable Code reader compares physical managed-asset counts against
 // its sealed inventory. A mirrored app draft can refer to the same blob twice.
 if(portableCode){references.sourceObjects=objects.size;references.codeImages=imageFiles.size;}
 references.externalRoots=[...new Set(references.externalRoots)].sort();return {references,issues};
}

const protectionPreparations=new WeakMap();
export const snapshotProfile=input=>captureProfile(input,false);
const PORTABLE_SCOPE='portable-stores-fixture-v1';
const PORTABLE_OWNERS=Object.freeze(['controller','sites-controller','sites-library','sites-bundles','source-objects','code-images']);
const PORTABLE_STORES=new Set(PORTABLE_OWNERS);
const PORTABLE_WORK_SCOPE='portable-work-fixture-v1';
const PORTABLE_WORK_OWNERS=Object.freeze(['work-controller','work-documents','work-assets','source-objects','code-images']);
const PORTABLE_CODE_SCOPE='portable-code-fixture-v1';
const PORTABLE_CODE_OWNERS=Object.freeze(['controller','source-objects','code-images']);
function assertPortableCodeManifest(manifest){
 if(!Array.isArray(manifest.dbs)||manifest.dbs.length!==1||manifest.dbs[0].storeId!=='controller'||!Array.isArray(manifest.assets)||manifest.assets.some(row=>!['controller','source-objects','code-images'].includes(row.storeId)||row.disposition!=='snapshot'||!['files','sqlite'].includes(row.kind)||row.destination!=='data/'+row.path))fail('UNSUPPORTED');
}
function assertPortableWorkManifest(manifest){
 const allowed=new Set(['work-controller','work-documents','work-assets','source-objects','code-images']);
 if(!Array.isArray(manifest.dbs)||manifest.dbs.length!==1||manifest.dbs[0].storeId!=='work-controller'||!Array.isArray(manifest.assets)||!manifest.assets.some(row=>row.path==='work/manifest.json')||manifest.assets.some(row=>!allowed.has(row.storeId)||row.disposition!=='snapshot'||!['files','sqlite'].includes(row.kind)||row.destination!=='data/'+row.path))fail('UNSUPPORTED');
}
function portableAsset(row){
 if(!PORTABLE_STORES.has(row.storeId)||!['files','sqlite'].includes(row.kind)||row.disposition!=='snapshot'||row.destination!=='data/'+row.path)return false;
 if(row.storeId==='controller')return row.kind==='sqlite'&&row.path==='musebench.sqlite';
 if(row.storeId==='sites-controller')return row.kind==='sqlite'&&row.path==='sites/generation/controller/musebench.sqlite';
 if(row.storeId==='sites-library')return row.kind==='files'&&row.path==='sites/library.json';
 if(row.storeId==='sites-bundles')return row.kind==='files'&&/^sites\/bundles\/[0-9a-f-]{36}-[a-f0-9]{64}\.json$/.test(row.path);
 return false;
}
function assertPortableManifest(manifest){
 if(!Array.isArray(manifest.dbs)||!Array.isArray(manifest.assets)||manifest.dbs.length!==2||new Set(manifest.dbs.map(row=>row.storeId)).size!==2||!manifest.dbs.some(row=>row.storeId==='controller')||!manifest.dbs.some(row=>row.storeId==='sites-controller')||manifest.dbs.some(row=>!PORTABLE_STORES.has(row.storeId))||manifest.assets.some(row=>!portableAsset(row))||!manifest.assets.some(row=>row.storeId==='sites-library'&&row.path==='sites/library.json')||!manifest.assets.some(row=>row.storeId==='sites-bundles'&&row.path.startsWith('sites/bundles/')))fail('UNSUPPORTED');
}
// An explicitly different, nonpromotable capability. This captures encrypted
// bytes without asserting they are readable or compatible with a native store.
export async function prepareProtectionSnapshot(input){
 const manifest=await captureProfile(input,true),capability=Object.freeze({manifest});
 protectionPreparations.set(capability,{manifest,fixture:input.fixtureCapability});return capability;
}
export function inspectProtectionPreparation(capability,fixture){
 const prepared=protectionPreparations.get(capability);
 if(!prepared||prepared.fixture!==fixture)fail('INVALID');
 return {manifest:structuredClone(prepared.manifest),verify:()=>validateCapturedSnapshot(prepared.manifest,fixture,true)};
}
function protectedLimitation(issue,manifest){
 return manifest.assets.some(asset=>asset.kind==='encrypted'&&issue==='UNSUPPORTED:'+asset.storeId);
}
async function captureProfile({fixtureCapability,lease,quiescence,destination,signal,portableCheck},protectionPreparation,portable=false){
 try{
  inspectFixtureCapability(fixtureCapability);if(signal!==undefined&&!(signal instanceof AbortSignal))fail('INVALID');
  const {barrier,receipt}=quiescence??{};if(!isProfileQuiescence(barrier))fail('INVALID');if(receipt?.registryFingerprint!==REGISTRY_FINGERPRINT)fail('UNSUPPORTED');if(portable){const owners=portable==='code'?PORTABLE_CODE_OWNERS:portable==='work'?PORTABLE_WORK_OWNERS:PORTABLE_OWNERS;if(receipt.scope!=='partial'||!Array.isArray(receipt.owners)||receipt.owners.length!==owners.length||owners.some(id=>!receipt.owners.some(owner=>owner.storeId===id)))fail('UNSUPPORTED');}else if(receipt.scope!=='whole-profile')fail('UNSUPPORTED');
  const native=claimNativeSnapshot(fixtureCapability,lease,destination);
  const work=barrier.withSnapshot(receipt,async()=>{
   if(signal?.aborted)fail('CANCELLED');const held=await native.verify();if(held.generation!==receipt.sourceGeneration)fail('STALE_OWNER');
   const captured=await native.capture();if(signal?.aborted)fail('CANCELLED');
   const manifest={schemaVersion:1,transactionId:randomUUID(),scope:portable==='code'?PORTABLE_CODE_SCOPE:portable==='work'?PORTABLE_WORK_SCOPE:portable?PORTABLE_SCOPE:protectionPreparation?'whole-profile-protection-preparation-fixture':'whole-profile-fixture',registryFingerprint:REGISTRY_FINGERPRINT,sourceGeneration:captured.sourceGeneration,stageDirectory:normalized(captured.stageDirectory),dbs:captured.dbs,assets:captured.files.map(file=>({...file,...(({storeId,kind,disposition})=>({storeId,kind,disposition}))(classifySnapshotPath(file.path))})),issues:[...captured.issues]};
   if(manifest.stageDirectory!==native.directory||manifest.sourceGeneration!==held.generation)fail('STALE_OWNER');
   if(portable==='code')assertPortableCodeManifest(manifest);else if(portable==='work')assertPortableWorkManifest(manifest);else if(portable)assertPortableManifest(manifest);
   // Run reference checks against immutable copied bytes while every owner is paused.
   const checked=await validateReferences(manifest,fixtureCapability);manifest.references=checked.references;manifest.issues.push(...checked.issues);
   await native.verifyCapture();if(portable){if(typeof portableCheck!=='function')fail('INVALID');await portableCheck(manifest);await native.verifyCapture();}const blocking=manifest.issues.filter(issue=>!protectionPreparation||!protectedLimitation(issue,manifest));if(blocking.length)fail(blocking.some(i=>i.startsWith('CORRUPT:'))?'CORRUPT':'UNSUPPORTED');
   if(signal?.aborted)fail('CANCELLED');const result=await native.complete(JSON.stringify(manifest));
   return Object.freeze({...manifest,status:protectionPreparation?'protection-preparation':'complete',manifestSha256:result.manifestSha256});
  });
  if(!signal)return await work;
  // Bound the caller's cancellation observation without detaching the actual
  // native operation from withSnapshot. Releasing owners or closing the lease
  // still waits for this original copy/verification promise to settle.
  let onAbort;const cancelled=new Promise((_,reject)=>{onAbort=()=>reject(new StorageError('CANCELLED'));if(signal.aborted)onAbort();else signal.addEventListener('abort',onAbort,{once:true});});
  try{return await Promise.race([work,cancelled]);}finally{signal.removeEventListener('abort',onAbort);}
 }catch(error){throw StorageError.from(error);}
}

export const validateSnapshot=(manifest,fixtureCapability)=>validateCapturedSnapshot(manifest,fixtureCapability,false);
async function validateCapturedSnapshot(manifest,fixtureCapability,protectionPreparation,portable=false){
 const issues=[];let allHashesMatch=true,allReferencesResolve=true,allRequiredStoresSupported=true;
 try{
  if(manifest?.status!==(protectionPreparation?'protection-preparation':'complete')||manifest.scope!==(portable==='code'?PORTABLE_CODE_SCOPE:portable==='work'?PORTABLE_WORK_SCOPE:portable?PORTABLE_SCOPE:protectionPreparation?'whole-profile-protection-preparation-fixture':'whole-profile-fixture')||manifest.registryFingerprint!==REGISTRY_FINGERPRINT)fail('INVALID');
  if(portable==='code')assertPortableCodeManifest(manifest);else if(portable==='work')assertPortableWorkManifest(manifest);else if(portable)assertPortableManifest(manifest);
  const file=stagePath(manifest,fixtureCapability,'snapshot-manifest.json'),bytes=await readFile(file);if(bytes.length>1024*1024||sha(bytes)!==manifest.manifestSha256)fail('CORRUPT');
  const stored=JSON.parse(bytes);const {status,manifestSha256,...supplied}=manifest;if(JSON.stringify(stored)!==JSON.stringify(supplied))fail('CORRUPT');
  if(!Array.isArray(manifest.assets)||manifest.assets.length>10000)fail('INVALID');const paths=new Set();
  for(const entry of manifest.assets){if(paths.has(entry.path)||!Number.isSafeInteger(entry.bytes)||entry.bytes<0||!/^[a-f0-9]{64}$/.test(entry.sha256)||!['data/','opaque/'].some(p=>entry.destination===p+entry.path))fail('CORRUPT');paths.add(entry.path);if(await hashFile(stagePath(manifest,fixtureCapability,entry.destination),entry.bytes)!==entry.sha256)fail('CORRUPT');}
 }catch{allHashesMatch=false;allReferencesResolve=false;issues.push('CORRUPT:manifest-or-bytes');}
 if(allHashesMatch){const checked=await validateReferences(manifest,fixtureCapability),blocking=checked.issues.filter(issue=>!protectionPreparation||!protectedLimitation(issue,manifest));if(blocking.length||JSON.stringify(checked.references)!==JSON.stringify(manifest.references)){allReferencesResolve=false;issues.push(...blocking,'CORRUPT:references');}}
 if(manifest?.issues?.length||!allHashesMatch){allRequiredStoresSupported=false;}
 const result={transactionId:manifest?.transactionId,manifestSha256:manifest?.manifestSha256,allHashesMatch,allReferencesResolve,allRequiredStoresSupported,issues};
 if(protectionPreparation)result.protectionPreparationValid=allHashesMatch&&allReferencesResolve&&!manifest.issues.some(issue=>!protectedLimitation(issue,manifest));
 return result;
}

/** Fresh, self-owned portable Sites capture. No existing profile is admitted. */
export async function createFreshPortableSitesSnapshot({siteFolder}={}){
 if(typeof siteFolder!=='string'||!path.isAbsolute(siteFolder))fail('INVALID');
 const [{mkdtemp,mkdir,writeFile,lstat,realpath,readdir},{tmpdir},{openMigrationFixture,checkedFixturePath},{openNativeFixtureStorage},{createProfileQuiescence,snapshotOwnerAliases},{createController},{createSitesService}]=await Promise.all([
  import('node:fs/promises'),import('node:os'),import('./contracts.mjs'),import('./storage-facade.mjs'),import('./quiescence.mjs'),import('../controller/index.mjs'),import('../sites/index.mjs')]);
 // Refuse installed profile trees and marked native/legacy profile ancestors
 // before creating any fixture. Input is an explicitly selected portable site.
 const portable=checkedFixturePath(siteFolder);if(!(await lstat(portable)).isDirectory()||(await realpath(portable)).toLowerCase()!==path.resolve(portable).toLowerCase())fail('PATH_UNSAFE');
 for(const base of [process.env.APPDATA,process.env.LOCALAPPDATA].filter(Boolean))for(const name of ['MuseBench','musebench-desktop','local.musebench']){const forbidden=path.resolve(base,name).toLowerCase(),input=portable.toLowerCase();if(input===forbidden||input.startsWith(forbidden+path.sep))fail('PATH_UNSAFE');}
 for(let at=portable;;at=path.dirname(at)){for(const marker of ['.musebench-native-profile.json','migration-fixture.json']){try{await lstat(path.join(at,marker));fail('PATH_UNSAFE');}catch(error){if(error?.code!=='ENOENT')throw error;}}const parent=path.dirname(at);if(parent===at)break;}
 // Only a newly created private fixture is ever a capture source. The selected
 // portable folder is read by the original Sites importer, not used as a root.
 const outer=await mkdtemp(path.join(tmpdir(),'muse-portable-sites-')),root=path.join(outer,'profile'),projects=path.join(outer,'projects');
 await mkdir(root);await mkdir(projects);await writeFile(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}),{flag:'wx'});
 const fixtureCapability=openMigrationFixture(root);let host,controller,sitesController,sites,barrier,receipt;
 try{
  host=await openNativeFixtureStorage(fixtureCapability);
  controller=await createController({dataDir:root,projectsDir:projects,newProjectsDir:projects,schedulePollMs:0});
  sitesController=await createController({dataDir:path.join(root,'sites','generation','controller'),projectsDir:projects,newProjectsDir:projects,snapshotStoreId:'sites-controller',schedulePollMs:0});
  sites=await createSitesService({dataDir:path.join(root,'sites'),providerFactory:()=>({})});
  const imported=await sites.importFolder(portable);if(imported.error||!imported.site?.id)fail('INVALID');
  barrier=createProfileQuiescence({requiredStores:PORTABLE_OWNERS});
  for(const owner of snapshotOwnerAliases(controller.snapshotOwner,['controller','source-objects','code-images']))barrier.registerOwner(owner);
  barrier.registerOwner(sitesController.snapshotOwner);
  for(const owner of sites.snapshotOwners.filter(owner=>['sites-library','sites-bundles'].includes(owner.storeId)))barrier.registerOwner(owner);
  receipt=await barrier.prepareSnapshot({transactionId:'portable-sites-'+randomUUID(),lease:host.lease});
  const namespace=async()=>{
   const dirs=new Set(['file-reviews','source-objects','code-images','sites','sites/bundles','sites/generation','sites/generation/controller','sites/generation/controller/file-reviews','sites/generation/controller/source-objects','sites/generation/controller/code-images']);
   const database=/^(?:musebench\.sqlite|sites\/generation\/controller\/musebench\.sqlite)(?:-wal|-shm|-journal)?$/;
   const names=[];async function walk(rel=''){for(const name of (await readdir(path.join(root,rel))).sort()){const next=rel?rel+'/'+name:name;if(!rel&&['migration-fixture.json','.storage-owner.lock','stages'].includes(name))continue;const absolute=checkedFixturePath(root,next),info=await lstat(absolute);names.push(next+(info.isDirectory()?'/':''));if(info.isDirectory()){if(!dirs.has(next))fail('UNSUPPORTED');await walk(next);}else if(!info.isFile()||!(database.test(next)||next==='sites/library.json'||/^sites\/bundles\/[0-9a-f-]{36}-[a-f0-9]{64}\.json$/.test(next)))fail('UNSUPPORTED');}}await walk();return JSON.stringify(names);
  };
  const before=await namespace();
  const manifest=await captureProfile({fixtureCapability,lease:host.lease,quiescence:{barrier,receipt},destination:await host.createStage(),portableCheck:async()=>{if(await namespace()!==before)fail('CONFLICT');}},false,true);
  const checked=await validateCapturedSnapshot(manifest,fixtureCapability,false,true);
  if(!checked.allHashesMatch||!checked.allReferencesResolve||!checked.allRequiredStoresSupported||checked.issues.length)fail('CORRUPT');
  await barrier.releaseSnapshot(receipt);receipt=null;
  await sites.close();sites=null;await sitesController.close();sitesController=null;await controller.close();controller=null;await host.close();host=null;
  return Object.freeze({scope:PORTABLE_SCOPE,fixtureRoot:root,snapshotDirectory:manifest.stageDirectory,manifestSha256:manifest.manifestSha256,siteId:imported.site.id});
 }catch(error){
  let settled=true;try{if(receipt)await barrier.releaseSnapshot(receipt);else if(barrier)await barrier.settled();}catch{settled=false;}
  if(settled){try{await sites?.close();await sitesController?.close();await controller?.close();await host?.close();}catch{settled=false;}}
  const failure=settled?StorageError.from(error):new StorageError('UNKNOWN');failure.fixtureRoot=root;throw failure;
 }
}

/** Import a selected Work package into a new owner, then seal that source. */
export async function createFreshPortableWorkSnapshot({workPackage,workArtifact}={}){
 const legacyArtifact=workArtifact!==undefined;
 if(legacyArtifact){if(workPackage!==undefined)fail('INVALID');workPackage=workArtifact;}
 if(typeof workPackage!=='string'||!path.isAbsolute(workPackage))fail('INVALID');
 const [{mkdtemp,mkdir,writeFile,lstat,readdir},{tmpdir},{openMigrationFixture},{openNativeFixtureStorage},{createProfileQuiescence,snapshotOwnerAliases},{openPortableWorkIntake}]=await Promise.all([
  import('node:fs/promises'),import('node:os'),import('./contracts.mjs'),import('./storage-facade.mjs'),import('./quiescence.mjs'),import('./portable-work-intake.mjs')]);
 const source=checkedFixturePath(workPackage);
 for(const base of [process.env.APPDATA,process.env.LOCALAPPDATA].filter(Boolean))for(const name of ['MuseBench','musebench-desktop','local.musebench']){const forbidden=path.resolve(base,name).toLowerCase(),input=source.toLowerCase();if(input===forbidden||input.startsWith(forbidden+path.sep))fail('PATH_UNSAFE');}
 for(let at=path.dirname(source);;at=path.dirname(at)){for(const marker of ['.musebench-native-profile.json','migration-fixture.json']){try{await lstat(path.join(at,marker));fail('PATH_UNSAFE');}catch(error){if(error?.code!=='ENOENT')throw error;}}const parent=path.dirname(at);if(parent===at)break;}
 const outer=await mkdtemp(path.join(tmpdir(),'muse-portable-work-')),root=path.join(outer,'profile'),projectsDir=path.join(outer,'projects');
 await mkdir(root);await mkdir(projectsDir);await writeFile(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}),{flag:'wx'});
 const fixtureCapability=openMigrationFixture(root);let host,intake,barrier,receipt;
 try{
  host=await openNativeFixtureStorage(fixtureCapability);
  intake=await openPortableWorkIntake({sourceFile:source,legacyArtifact,fixtureCapability,projectsDir});
  barrier=createProfileQuiescence({requiredStores:PORTABLE_WORK_OWNERS});
  for(const owner of intake.workSnapshotOwners){if(owner.storeId==='work-controller'){for(const alias of snapshotOwnerAliases(owner,['work-controller','source-objects','code-images']))barrier.registerOwner(alias);}else barrier.registerOwner(owner);}
  barrier.registerOwner(intake.assetSnapshotOwner);
  receipt=await barrier.prepareSnapshot({transactionId:'portable-work-'+randomUUID(),lease:host.lease});
  const namespace=async()=>{
   const names=[];async function walk(rel=''){for(const name of (await readdir(path.join(root,rel))).sort()){const next=rel?rel+'/'+name:name;if(!rel&&['migration-fixture.json','.storage-owner.lock','stages'].includes(name))continue;const absolute=checkedFixturePath(root,next),info=await lstat(absolute);names.push(next+(info.isDirectory()?'/':''));if(info.isDirectory()){if(next!=='work'&&!['work/controller','work/documents','work/studio/assets'].some(prefix=>next===prefix||next.startsWith(prefix+'/'))&&!['work/studio','work/artifacts'].includes(next))fail('UNSUPPORTED');await walk(next);}else{const row=classifySnapshotPath(next),sidecar=/^work\/controller\/musebench\.sqlite-(?:wal|shm|journal)$/.test(next);if(!info.isFile()||!sidecar&&(!['work-controller','work-documents','work-assets','source-objects','code-images'].includes(row.storeId)||row.disposition!=='snapshot'))fail('UNSUPPORTED');}}}await walk();return JSON.stringify(names);
  };
  const before=await namespace();await intake.verifySource();
  const manifest=await captureProfile({fixtureCapability,lease:host.lease,quiescence:{barrier,receipt},destination:await host.createStage(),portableCheck:async manifest=>{
   await intake.verifySource();if(await namespace()!==before)fail('CONFLICT');
   if(!legacyArtifact)manifest.workPackage=structuredClone(intake.receipt.workPackage);
   const item=intake.receipt.itemId;if(!UUID.test(item))fail('CORRUPT');const documentPrefix=`work/documents/${sha(item)}/`,assetPrefix=`work/studio/assets/${item}/assets/`;
   for(const asset of manifest.assets){const name=asset.path;if(name==='work/controller/musebench.sqlite'||name==='work/manifest.json'||/^work\/controller\/source-objects\/[a-f0-9]{64}$/.test(name))continue;
    if(legacyArtifact){if(name===`work/artifacts/${item}.json`&&asset.sha256===intake.receipt.artifactSha256)continue;fail('UNSUPPORTED');}
    if(name.startsWith(documentPrefix)&&/^(?:revisions(?:\.previous)?\.json|work-document\.json|snapshots\/r\d+-[a-f0-9]{64}\.json)$/.test(name.slice(documentPrefix.length)))continue;
    if(name.startsWith(assetPrefix)&&/^(?:catalog\.json|originals\/[a-f0-9]{64}\.(?:png|jpg|jpeg|webp|docx|pptx|zip|mp4|mov|webm|mkv|mp3|wav|m4a|ogg|aac)|thumbnails\/[a-f0-9]{64}\.png)$/.test(name.slice(assetPrefix.length)))continue;
    fail('UNSUPPORTED');
   }
   const expected=path.resolve(projectsDir,'work-'+item).toLowerCase();if(manifest.references.externalRoots.some(root=>path.resolve(root).toLowerCase()!==expected))fail('UNSUPPORTED');
  }},false,'work');
  const checked=await validateCapturedSnapshot(manifest,fixtureCapability,false,'work');if(!checked.allHashesMatch||!checked.allReferencesResolve||!checked.allRequiredStoresSupported||checked.issues.length)fail('CORRUPT');
  await intake.verifySource();const sourceReceipt=intake.receipt;await barrier.releaseSnapshot(receipt);receipt=null;await intake.close();intake=null;await host.close();host=null;
  return Object.freeze({scope:PORTABLE_WORK_SCOPE,fixtureRoot:root,snapshotDirectory:manifest.stageDirectory,manifestSha256:manifest.manifestSha256,...sourceReceipt});
 }catch(error){let settled=true;try{if(receipt)await barrier.releaseSnapshot(receipt);else if(barrier)await barrier.settled();}catch{settled=false;}if(settled){try{await intake?.close();await host?.close();}catch{settled=false;}}const failure=settled?StorageError.from(error):new StorageError('UNKNOWN');failure.fixtureRoot=root;throw failure;}
}

/** Produce an explicitly synthetic Code source through the real controller. */
export function createFreshPortableCodeDemoSnapshot(){
 return createFreshPortableCodeSnapshot(null);
}

/** Import a user-selected detached conversation export through the original controller. */
export function createFreshPortableCodeConversationSnapshot({conversationFile}={}){
 if(typeof conversationFile!=='string'||!path.isAbsolute(conversationFile)||!/[.](json|md|txt)$/i.test(conversationFile))fail('INVALID');
 return createFreshPortableCodeSnapshot(path.resolve(conversationFile));
}
/** Capture a closed disposable source without opening its DB or workspace in a controller. */
export async function createPortableClosedCodeSnapshot({sourceProfile}={}){
 if(process.platform!=='win32')fail('UNSUPPORTED');
 if(typeof sourceProfile!=='string'||!path.isAbsolute(sourceProfile))fail('INVALID');
 const [{mkdtemp,writeFile},{tmpdir},{openMigrationFixture},{openNativeFixtureStorage},{createProfileQuiescence,createSnapshotAdmission,snapshotOwnerAliases},{execFile},{promisify},{fileURLToPath}]=await Promise.all([
  import('node:fs/promises'),import('node:os'),import('./contracts.mjs'),import('./storage-facade.mjs'),import('./quiescence.mjs'),import('node:child_process'),import('node:util'),import('node:url')]);
 const source=path.resolve(sourceProfile);
 for(const base of [process.env.APPDATA,process.env.LOCALAPPDATA].filter(Boolean)){
  for(const name of ['MuseBench','musebench-desktop','local.musebench','Programs/MuseBench']){
   const rel=path.relative(path.resolve(base,name),source);
   if(!rel||!path.isAbsolute(rel)&&rel!=='..'&&!rel.startsWith('..'+path.sep))fail('PATH_UNSAFE');
  }
 }
 const original=openMigrationFixture(source);
 const root=await mkdtemp(path.join(tmpdir(),'muse-portable-closed-code-'));
 await writeFile(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}),{flag:'wx'});
 const fixtureCapability=openMigrationFixture(root);
 const executable=fileURLToPath(new URL('../../rust/target/debug/examples/storage_profile_fixture.exe',import.meta.url));
 let host,receipt,clone;
 const barrier=createProfileQuiescence({requiredStores:PORTABLE_CODE_OWNERS});
 // The copy helper is the private clone's only producer. Its completion releases
 // all source file handles; no controller or background GC runs against this clone.
 const producer=createSnapshotAdmission({storeId:'controller',drain:async()=>{if(!clone)fail('BUSY');},
  inspect:()=>({childrenStopped:!!clone,gcPaused:true,unknownWork:!clone})});
 try{
  const {copy}=producer.guard({async copy(){
   let stdout;
   try{({stdout}=await promisify(execFile)(executable,[source,'--copy-closed-code',root],{windowsHide:true,timeout:600000,maxBuffer:4096}));}
   catch(error){const code=String(error.stderr??'').trim();if(['BUSY','CONFLICT','INVALID','UNSUPPORTED','PATH_UNSAFE','STALE_OWNER','IO'].includes(code))fail(code);throw error;}
   clone=JSON.parse(stdout);if(clone.scope!=='closed-disposable-code-v1'||!Number.isSafeInteger(clone.files)||clone.files<1||!Number.isSafeInteger(clone.bytes))fail('CORRUPT');
   // Recover committed WAL on the private working copy. A settled rollback
   // journal mode keeps later read-only snapshot handles from creating sidecars.
   const copyDb=new DatabaseSync(sqliteFilePath(checkedFixturePath(root,'musebench.sqlite')));
   try{
    copyDb.exec('PRAGMA trusted_schema=OFF');
    if(copyDb.prepare('PRAGMA journal_mode=DELETE').get().journal_mode!=='delete')fail('BUSY');
   }finally{copyDb.close();}
  }});
  await copy();
  inspectFixtureCapability(original);
  host=await openNativeFixtureStorage(fixtureCapability);
  for(const owner of snapshotOwnerAliases(producer.snapshotOwner,PORTABLE_CODE_OWNERS))barrier.registerOwner(owner);
  receipt=await barrier.prepareSnapshot({transactionId:'portable-code-'+randomUUID(),lease:host.lease});
  const manifest=await captureProfile({fixtureCapability,lease:host.lease,quiescence:{barrier,receipt},destination:await host.createStage(),portableCheck:assertPortableCodeManifest},false,'code');
  const validated=await validateCapturedSnapshot(manifest,fixtureCapability,false,'code');
  if(!validated.allHashesMatch||!validated.allReferencesResolve||!validated.allRequiredStoresSupported||validated.issues.length)fail('CORRUPT');
  return Object.freeze({scope:PORTABLE_CODE_SCOPE,fixtureRoot:root,snapshotDirectory:manifest.stageDirectory,manifestSha256:manifest.manifestSha256,intake:clone});
 }catch(error){const failure=StorageError.from(error);failure.fixtureRoot=root;throw failure;}
 finally{try{if(receipt)await barrier.releaseSnapshot(receipt);else await barrier.settled();}finally{await host?.close();}}
}
async function createFreshPortableCodeSnapshot(conversationFile){
 const [{mkdtemp,mkdir,writeFile,lstat,readdir},{tmpdir},{openMigrationFixture},{openNativeFixtureStorage},{createProfileQuiescence,snapshotOwnerAliases},{createController}]=await Promise.all([
  import('node:fs/promises'),import('node:os'),import('./contracts.mjs'),import('./storage-facade.mjs'),import('./quiescence.mjs'),import('../controller/index.mjs')]);
 const outer=await mkdtemp(path.join(tmpdir(),'muse-portable-code-')),root=path.join(outer,'profile'),projectsDir=path.join(outer,'projects'),project=path.join(projectsDir,conversationFile?'Imported conversations':'demo');
 await mkdir(root);await mkdir(projectsDir);await mkdir(project);if(!conversationFile)await writeFile(path.join(project,'README.md'),'# Disposable Code migration example\n');await writeFile(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}),{flag:'wx'});
 const fixtureCapability=openMigrationFixture(root);let host,controller,barrier,receipt;
 try{
  host=await openNativeFixtureStorage(fixtureCapability);controller=await createController({dataDir:root,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
  let state=await controller.dispatch({type:'openProject',path:project});if(state.error||!state.activeProject?.id)fail('CORRUPT');
  const projectId=state.activeProject.id;
  let intake;
  if(conversationFile){
   const {importPortableConversations}=await import('./portable-code-conversations.mjs');
   intake=await importPortableConversations(controller,conversationFile,outer);
  }else{
   state=await controller.dispatch({type:'newTask',request:'Disposable local migration example',mode:'manual'});if(state.error||!state.task?.id)fail('CORRUPT');
   const taskId=state.task.id;
   await controller.saveCodeDraft({projectId,taskId,text:'Disposable draft for local migration review.',files:[],images:[],mode:'chat'});
   intake={taskId};
  }
  barrier=createProfileQuiescence({requiredStores:PORTABLE_CODE_OWNERS});for(const owner of snapshotOwnerAliases(controller.snapshotOwner,PORTABLE_CODE_OWNERS))barrier.registerOwner(owner);
  receipt=await barrier.prepareSnapshot({transactionId:'portable-code-'+randomUUID(),lease:host.lease});
  const namespace=async()=>{const names=[];async function walk(rel=''){for(const name of (await readdir(path.join(root,rel))).sort()){const next=rel?rel+'/'+name:name;if(!rel&&['migration-fixture.json','.storage-owner.lock','stages'].includes(name))continue;const info=await lstat(checkedFixturePath(root,next));names.push(next+(info.isDirectory()?'/':''));if(info.isDirectory()){if(!['file-reviews','source-objects','code-images'].includes(next))fail('UNSUPPORTED');await walk(next);}else if(!info.isFile()||!(/^(?:musebench\.sqlite(?:-wal|-shm|-journal)?|source-objects\/[a-f0-9]{64})$/.test(next)))fail('UNSUPPORTED');}}await walk();return JSON.stringify(names);};
  const before=await namespace(),manifest=await captureProfile({fixtureCapability,lease:host.lease,quiescence:{barrier,receipt},destination:await host.createStage(),portableCheck:async manifest=>{if(await namespace()!==before)fail('CONFLICT');if(manifest.assets.some(row=>row.path!=='musebench.sqlite'&&!/^source-objects\/[a-f0-9]{64}$/.test(row.path)))fail('UNSUPPORTED');if(manifest.references.externalRoots.some(value=>path.resolve(value).toLowerCase()!==project.toLowerCase()))fail('UNSUPPORTED');}},false,'code');
  const checked=await validateCapturedSnapshot(manifest,fixtureCapability,false,'code');if(!checked.allHashesMatch||!checked.allReferencesResolve||!checked.allRequiredStoresSupported||checked.issues.length)fail('CORRUPT');
  await barrier.releaseSnapshot(receipt);receipt=null;await controller.close();controller=null;await host.close();host=null;
  return Object.freeze({scope:PORTABLE_CODE_SCOPE,fixtureRoot:root,snapshotDirectory:manifest.stageDirectory,manifestSha256:manifest.manifestSha256,projectId,...intake});
 }catch(error){let settled=true;try{if(receipt)await barrier.releaseSnapshot(receipt);else if(barrier)await barrier.settled();}catch{settled=false;}if(settled){try{await controller?.close();await host?.close();}catch{settled=false;}}const failure=settled?StorageError.from(error):new StorageError('UNKNOWN');failure.fixtureRoot=root;throw failure;}
}
