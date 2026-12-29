import {inspectWorkRaster} from '../work/assets.mjs';
import {createWorkAssetStore} from '../work/assets.mjs';
import {importDocx} from '../work/import-docx.mjs';
import {importPptx} from '../work/import-pptx.mjs';
import {inspectStaticWebp} from '../../electron/visual-tools.mjs';
import {supportsSavedRender, referencesRenderAsset} from './ordinary-work-render-format.mjs';
// Source-private read owner for the original ordinary profile. This module is
// not a channel endpoint; the native worker must retain and drain its parent.
import path from 'node:path';
import {isDeepStrictEqual} from 'node:util';
import {WORK_LIMITS} from '../shared/work-limits.mjs';
import {validateArtifact} from '../shared/work-artifacts.mjs';
import {validateWorkDocument} from '../shared/work-documents.mjs';
import {createWorkDocument} from '../shared/work-documents.mjs';
import {createOrdinaryBrandReader} from './ordinary-work-brands.mjs';
import {createOrdinarySavedJobsReader} from './ordinary-work-jobs.mjs';
import {createHash,randomUUID} from 'node:crypto';
import {lstat,mkdir,realpath,open,open as openFile} from 'node:fs/promises';
import {CREATIVE_TEMPLATES,filterCreativeTemplates} from '../shared/work-creative-catalog.mjs';
import {instantiateWorkTemplate} from '../shared/work-creative-catalog.mjs';
import {DatabaseSync} from 'node:sqlite';
import {sqliteFilePath} from '../shared/sqlite-path.mjs';
import {createWorkService,MAX_WORK_ITEMS,WORK_MANIFEST_MAX_BYTES} from '../work/index.mjs';
import {validatePointer} from '../work/document-store.mjs';
import {createWorkServiceAdapter} from './work-service-adapter.mjs';
import {createEditorServiceAdapter} from './editor-service-adapter.mjs';
import {EDITOR_DOCUMENT_URL,EDITOR_DRAFT_METHODS,parseEditorRequest} from '../shared/native-editor-protocol.mjs';
import {applyWorkOperations} from '../shared/work-operations.mjs';
import {creativeWorkPreview,legacyWorkPreview,slideWorkPreview} from './ordinary-creative-preview.mjs';
import {utf8Prefix} from '../shared/native-host-protocol.mjs';

const inside=(root,file)=>{const rel=path.relative(root,file);return rel===''||!path.isAbsolute(rel)&&rel!=='..'&&!rel.startsWith('..'+path.sep);};
const same=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
async function directory(parent,name){
 const file=path.join(parent,name);try{await mkdir(file);}catch(error){if(error.code!=='EEXIST')throw error;}
 const stat=await lstat(file),canonical=await realpath(file);
 if(!stat.isDirectory()||stat.isSymbolicLink()||!same(canonical,file))throw Error('Work directory unavailable.');
 return canonical;
}
async function validateController(dataDir,workspaces,authorize){
 const controller=path.join(dataDir,'controller');
 try{const stat=await lstat(controller);if(!stat.isDirectory()||stat.isSymbolicLink()||!same(await realpath(controller),controller))throw Error('Work controller directory changed.');}catch(error){if(error.code==='ENOENT')return;throw error;}
 const file=path.join(controller,'musebench.sqlite');
 for(const entry of [file,file+'-wal',file+'-shm',file+'-journal']){
  try{const stat=await lstat(entry);if(!stat.isFile()||stat.isSymbolicLink()||stat.nlink!==1||!same(await realpath(entry),entry))throw Error('Work database entry changed.');}
  catch(error){if(error.code!=='ENOENT')throw error;}
 }
 const exists=await lstat(file).catch(error=>{if(error.code==='ENOENT')return null;throw error;});
 if(!exists)return;
 const db=new DatabaseSync(sqliteFilePath(file),{readOnly:true});
 try{
  const saved=db.prepare('SELECT json FROM app WHERE id=1').get();
  if(saved){const state=JSON.parse(saved.json);if(!Array.isArray(state.projects??[]))throw Error('Invalid Work project inventory.');
   for(const project of [...(state.projects??[]),state.activeProject]){if(!project)continue;
    if(typeof project.root!=='string'||!path.isAbsolute(project.root)||!inside(workspaces,project.root))throw Error('Work project outside retained workspace.');
    const canonical=await realpath(project.root);if(!inside(workspaces,canonical)||!same(canonical,project.root)||await authorize(project.root)!==project.root)throw Error('Work project owner changed.');
   }
  }
 }finally{db.close();}
}
// Read only the retained Studio template file. Never follow a redirected directory,
// link or an unbounded file; the held identity must still name the same entry.
async function templateSnapshot(data,selectedId){
 let dir=data;
 for(const name of ['studio','templates']){dir=path.join(dir,name);let st;try{st=await lstat(dir);}catch(e){if(e.code==='ENOENT')return templateCatalog(null,selectedId);throw e;}if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(dir),dir))throw Error('Template owner changed.');}
 const file=path.join(dir,'templates.json');let before;try{before=await lstat(file);}catch(e){if(e.code==='ENOENT')return templateCatalog(null,selectedId);throw e;}
 if(!before.isFile()||before.isSymbolicLink()||before.nlink!==1||before.size>2*1024*1024||!same(await realpath(file),file))throw Error('Template file unavailable.');
 const h=await open(file,'r');try{const held=await h.stat();const beforeId=await lstat(file,{bigint:true}),heldId=await h.stat({bigint:true});if(!held.isFile()||held.nlink!==1||(beforeId.dev!==0n&&heldId.dev!==beforeId.dev)||heldId.ino!==beforeId.ino||held.size>2*1024*1024)throw Error('Template file changed.');
  const bytes=Buffer.alloc(held.size+1);let n=0;while(n<bytes.length){const part=await h.read(bytes,n,bytes.length-n,n);if(!part.bytesRead)break;n+=part.bytesRead;}const after=await h.stat(),named=await lstat(file),namedId=await lstat(file,{bigint:true});
  if(n!==held.size||after.size!==held.size||after.mtimeMs!==held.mtimeMs||named.isSymbolicLink()||named.nlink!==1||(namedId.dev!==0n&&namedId.dev!==heldId.dev)||namedId.ino!==heldId.ino||!same(await realpath(file),file))throw Error('Template file changed.');
  return templateCatalog(bytes.subarray(0,n),selectedId);
 }finally{await h.close();}
}
// Verify the retained local entry without resolving a caller-supplied path.
// The handle, named entry and every managed ancestor must stay the same while
// bounded bytes are read. No file is created or repaired by this check.
async function readOwnedWorkFile(data,parts,limit){
 let dir=data;for(const name of parts.slice(0,-1)){dir=path.join(dir,name);const st=await lstat(dir);if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(dir),dir))throw Error('Work storage owner changed.');}
 const file=path.join(dir,parts.at(-1)),entry=await lstat(file,{bigint:true});
 if(!entry.isFile()||entry.isSymbolicLink()||entry.nlink!==1n||entry.size>BigInt(limit)||!same(await realpath(file),file))throw Error('Work saved entry unavailable.');
 const handle=await open(file,'r');try{const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||before.ino!==entry.ino||entry.dev!==0n&&before.dev!==entry.dev||before.size>BigInt(limit))throw Error('Work saved entry changed.');
  const buffer=Buffer.alloc(Number(before.size)+1);let n=0;while(n<buffer.length){const part=await handle.read(buffer,n,buffer.length-n,n);if(!part.bytesRead)break;n+=part.bytesRead;}
  const after=await handle.stat({bigint:true}),named=await lstat(file,{bigint:true});if(n!==Number(before.size)||after.ino!==before.ino||after.size!==before.size||after.mtimeNs!==before.mtimeNs||after.ctimeNs!==before.ctimeNs||named.isSymbolicLink()||named.nlink!==1n||named.ino!==before.ino||named.dev!==0n&&named.dev!==before.dev||!same(await realpath(file),file))throw Error('Work saved entry changed.');
  return buffer.subarray(0,n);
 }finally{await handle.close();}
}
function templateLayout(template){
 if(!template.document)return null;
 let document;
 try{document=validateWorkDocument(template.document);}catch{return null;}
 if(document.kind!==template.kind)return null;
 const {data}=document;
 const count=(number,unit)=>number+' '+unit+(number===1?'':'s');
 switch(document.kind){
  case 'document':return count(data.blocks.length,'block')+' · '+data.page.width+' × '+data.page.height+' pt';
  case 'slides':return count(data.slides.length,'slide')+' · '+data.width+' × '+data.height+' px';
  case 'motion':return count(data.scenes.length,'scene')+' · '+data.width+' × '+data.height+' px · '+data.fps+' fps';
  case 'video':return count(data.tracks.length,'track')+' · '+data.width+' × '+data.height+' px · '+data.frameRate.numerator+'/'+data.frameRate.denominator+' fps';
  case 'design':
  case 'image':{
   const active=data.artboards.find(board=>board.id===data.activeArtboardId);
   return count(data.artboards.length,'artboard')+(active?' · active artboard '+active.width+' × '+active.height+' px':'');
  }
  default:return null;
 }
}
function templateCatalog(bytes,selectedId){
 const raw=bytes===null?{version:1,templates:[],favorites:[]}:JSON.parse(bytes.toString('utf8'));
 if(raw.version!==1||!Array.isArray(raw.templates)||!Array.isArray(raw.favorites)||raw.templates.length>2000||raw.favorites.length>3000||raw.favorites.some(id=>typeof id!=='string'||id.length>200))throw Error('Invalid template catalog.');
 let layout=null,selectedTemplate=null;
 const ids=new Set(),items=[...CREATIVE_TEMPLATES,...raw.templates].map(t=>{
  if(!t||typeof t.id!=='string'||!t.id||t.id.length>200||ids.has(t.id)||typeof t.title!=='string'||t.title.length>200||typeof t.category!=='string'||t.category.length>200||typeof t.kind!=='string'||t.kind.length>32||t.description!==undefined&&(typeof t.description!=='string'||t.description.length>500)||typeof t.builtin!=='boolean')throw Error('Invalid template metadata.');ids.add(t.id);
  if(t.id===selectedId){layout=templateLayout(t);selectedTemplate=t;}
  return {id:t.id,title:t.title,description:t.description??'',category:t.category,kind:t.kind,builtin:t.builtin,favorite:raw.favorites.includes(t.id)};
 });return {revision:createHash('sha256').update(bytes??Buffer.from('absent')).digest('hex'),items,layout,selectedTemplate};
}
// Extract only saved document text. Source URLs are displayed as text and are
// never opened; layout, image bytes and chart graphics are not loaded.
function documentPreview(data){
 if(!data||!Array.isArray(data.blocks)||!data.page)return {text:null,notice:'This saved item contains content that this read-only preview cannot display.'};
 const sections=[];
 const append=part=>{if(typeof part!=='string')throw Error('Invalid saved document text.');sections.push(part);};
 const runs=value=>{if(!Array.isArray(value)||!value.every(run=>typeof run?.text==='string'))throw Error('Invalid saved document runs.');return value.map(run=>run.text).join('');};
 if(data.page.header)append('Header: '+data.page.header);
 for(const block of data.blocks){
  if(!block||typeof block.type!=='string')throw Error('Invalid saved document block.');
  let part;
  switch(block.type){
   case 'paragraph': part=runs(block.runs);break;
   case 'heading': if(!Number.isInteger(block.level)||block.level<1||block.level>6)throw Error('Invalid saved heading.');part=`Heading ${block.level}: ${runs(block.runs)}`;break;
   case 'list':
    if(typeof block.ordered!=='boolean'||!Array.isArray(block.items))throw Error('Invalid saved list.');
    part=block.items.map((item,index)=>(block.ordered?`${index+1}. `:'• ')+runs(item?.runs)).join('\n');break;
   case 'table':
    if(!Array.isArray(block.columns)||!block.columns.length||!block.columns.every(cell=>typeof cell==='string')||!Array.isArray(block.rows)||!block.rows.every(row=>Array.isArray(row)&&row.length===block.columns.length&&row.every(cell=>typeof cell==='string')))throw Error('Invalid saved table.');
    part=[block.columns,...block.rows].map(row=>row.join(' | ')).join('\n');break;
   case 'pageBreak': part='[Page break]';break;
   case 'image':
    if(typeof block.alt!=='string')throw Error('Invalid saved image.');part=block.alt?`[Image: ${block.alt}]`:'[Image: no description]';break;
   case 'chart':
    if(!block.chart||block.chart.title!==undefined&&typeof block.chart.title!=='string')throw Error('Invalid saved chart.');part=block.chart.title?`[Chart: ${block.chart.title}]`:'[Chart]';break;
   default: part='[Unsupported content]';break;
  }
  if(block.source!==undefined){if(typeof block.source?.label!=='string'||block.source.url!==undefined&&typeof block.source.url!=='string')throw Error('Invalid saved source.');part+=`\nSource: ${block.source.label}`+(block.source.url?` — ${block.source.url}`:'');}
  append(part);
 }
 if(data.page.footer)append('Footer: '+data.page.footer);
 return {text:sections.join('\n\n'),notice:'Read-only text of the recorded saved revision. Layout and graphics are not shown; source links are text only.'};
}
const unavailable=()=>{throw Error('Provider execution is unavailable in this Work reader.');};
const runtime=Object.freeze({snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable});
const methods=Object.freeze(['work.library.read','work.document.read','work.document.readChunk']);
export async function openOrdinaryWorkReader(binding){
 if(!binding||typeof binding.generation!=='string'||!binding.generation||typeof binding.assertCurrent!=='function'||typeof binding.authorizeProject!=='function'||!path.isAbsolute(binding.dataDir??'')||!path.isAbsolute(binding.newProjectsDir??''))throw Error('Ordinary Work owner unavailable.');
 await binding.assertCurrent();
 const data=await directory(binding.dataDir,'work'),workspaces=await directory(binding.newProjectsDir,'musebench-native-workspaces');
 await binding.assertCurrent();await validateController(data,workspaces,binding.authorizeProject);await binding.assertCurrent();
 let work,adapter,editor,editorView,mediaLease,exportSession,assetStore,officeTransfer=null,exporting=false,closing=false,closed=false,closePromise,sequence=0,renaming=false,renameUnknown=false,selected=null,publicationState=null;
 const officeReviews=new Map();
 const issued=new Map(),assetCursors=new Map(),assetPreviews=new Map();let issuedRevision=null,issuedScope=null,selection=0,previewSession=null,editorCommitContext=null;
 const templateIssued=new Map(),templateCursors=new Map();let templateSerial=0,templateRevision=null,templateScope=null;
 try{
  work=await createWorkService({dataDir:data,projectsDir:workspaces,runtime,publishWorkFile:typeof binding.publishWorkFile==='function'?async fields=>{
   const state=publicationState,phases=state?.create?['snapshot','pointer','mirror','manifest']:['snapshot','backup','pointer','mirror','manifest'];
   if(!renaming||!state||fields.itemId!==state.itemId||fields.expectedRevision!==state.expectedRevision||fields.phase!==phases[state.index]||!Number.isSafeInteger(fields.revision)||(state.create?fields.revision!==0:fields.revision<=state.expectedRevision)||state.revision!==null&&fields.revision!==state.revision||!Number.isSafeInteger(fields.bytes)||fields.bytes<1||!/^[a-f0-9]{64}$/.test(fields.sha256??''))throw Error('Work publication owner unavailable.');
   const temp=fields.phase==='manifest'?/^\.work-[0-9a-f-]{36}\.tmp$/:/^\.work-document-[0-9a-f-]{36}\.tmp$/;
   const destination={snapshot:`r${fields.revision}-${fields.sha256}.json`,backup:'revisions.previous.json',pointer:'revisions.json',mirror:'work-document.json',manifest:'manifest.json'}[fields.phase];
   if(!temp.test(fields.tempLeaf??'')||fields.destinationLeaf!==destination)throw Error('Invalid Work publication leaf.');
   state.revision=fields.revision;
   await binding.assertCurrent();await binding.assertWorkMutation();
   if(fields.phase==='manifest'){
    const before=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES).catch(error=>error.code==='ENOENT'?null:Promise.reject(error));
    if(state.manifestHash===null?before!==null:!before||createHash('sha256').update(before).digest('hex')!==state.manifestHash)throw Error('The reviewed Work library changed during save.');
   }
   state.attempted=true;await binding.publishWorkFile(fields);state.index++;
  }:undefined});await binding.assertCurrent();
  if(work.getState().error)throw Error('Work library unavailable.');
  const editorCommit=async request=>{
   const context=editorCommitContext,view=context?.view;
   if(!view||view.presentation!=='editable'||request.itemId!==view.itemId||request.expectedRevision!==view.documentRevision||!Array.isArray(request.operations))throw Object.assign(Error('Editor write was not admitted.'),{code:'rejected'});
   const item=issued.get(view.itemId),serial=selection,previousRevision=view.documentRevision,previousLibraryRevision=view.libraryRevision;
   await editorCurrent(view);await binding.assertWorkMutation();
   const manifestBytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),manifest=JSON.parse(manifestBytes.toString('utf8'));
   if(createHash('sha256').update(manifestBytes).digest('hex')!==selected.manifestHash)throw Object.assign(Error('Work library changed.'),{code:'rejected'});
   const current=await work.readWorkDocument(view.itemId,{revision:previousRevision});
   if(current.recovered||current.revision!==previousRevision||current.document?.kind!==view.kind||current.document.id!==view.itemId)throw Object.assign(Error('Saved document changed.'),{code:'rejected'});
   if(request.operations.some(op=>!['replaceData','rename','replaceAssets'].includes(op?.type)||op.type==='replaceAssets'&&!isDeepStrictEqual(op.assets,current.document.assets)))throw Object.assign(Error('Unsupported editor operation.'),{code:'rejected'});
   const expected=applyWorkOperations(current.document,request.operations);
   await editorCurrent(view);await binding.assertWorkMutation();
   clearExport();renaming=true;publicationState={itemId:view.itemId,expectedRevision:previousRevision,revision:null,index:0,manifestHash:selected.manifestHash};
   try {
    const saved=await work.withOwnedPublication({itemId:view.itemId,expectedRevision:previousRevision},()=>work.commitWorkEdit(request),manifest);
    if(publicationState.index!==5||saved?.warning||!Number.isSafeInteger(saved?.revision)||saved.revision<=previousRevision)throw Error('Incomplete editor publication.');
    await binding.assertCurrent();await binding.assertWorkMutation();
    const after=await work.readWorkDocument(view.itemId,{revision:saved.revision});
    if(after.recovered||after.revision!==saved.revision||!after.document)throw Error('Editor postimage unavailable.');
    expected.revision=saved.revision;expected.updatedAt=after.document.updatedAt;
    if(!isDeepStrictEqual(after.document,expected))throw Error('Editor postimage changed.');
    const afterBytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),afterManifest=JSON.parse(afterBytes.toString('utf8'));
    const expectedRow=manifest.items.find(row=>row.item.id===view.itemId);if(!expectedRow)throw Error('Editor library item absent.');
    Object.assign(expectedRow.item,{title:after.document.title,updatedAt:after.document.updatedAt,documentRevision:saved.revision});
    if(!isDeepStrictEqual(afterManifest,manifest)||serial!==selection||issued.get(view.itemId)!==item)throw Error('Editor library postimage changed.');
    context.publication={itemId:view.itemId,previousLibraryRevision,previousRevision,documentRevision:saved.revision,manifestHash:createHash('sha256').update(afterBytes).digest('hex'),item:structuredClone(expectedRow.item)};
    return saved;
   } catch(error){renameUnknown=true;throw Object.assign(Error('Editor save outcome is unknown.'),{code:'unknown',cause:error});}
   finally{publicationState=null;renaming=false;}
  };
  const facade={...work,commitWorkEdit:request=>editorCommitContext?editorCommit(request):work.commitWorkEdit(request)};
  const studio={dispatch:request=>{if(request?.type!=='commit'||!editorCommitContext)throw Error('Editor operation unavailable.');return editorCommit(request);}};
  adapter=createWorkServiceAdapter({work:facade,studio,studioCapabilities:['commit'],generation:binding.generation,suppressTransientTransferInvalidation:true,readTransferHead:async({itemId,expectedRevision})=>{const view=editorView;if(!view||view.presentation!=='editable'||view.itemId!==itemId||view.documentRevision!==expectedRevision)throw Error('Selected editor changed.');await editorCurrent(view);const result=await work.readWorkDocument(itemId,{revision:expectedRevision});await editorCurrent(view);if(result.recovered||result.revision!==expectedRevision)throw Error('Selected editor head unavailable.');return result;}});
  editor=createEditorServiceAdapter({work:adapter,generation:binding.generation,allowPinnedCurrentRead:true,readRevision:async({itemId})=>{const view=editorView;if(!view||view.itemId!==itemId)throw Error('Editor owner unavailable.');await editorCurrent(view);return view.documentRevision;}});
  const revokeEditor=async({force=false}={})=>{const old=editorView;if(old?.presentation==='editable'&&!old.flushConfirmed&&!force)throw Error('Save and close the current editor first.');editorView=null;await closeMedia();if(old)await editor.revokeView(old.viewId);};
  const grant=adapter.registerOwner({ownerId:'ordinary-work-reader',role:'native',methods:[...methods],commands:[]});
  async function read(method,params={}){
   if(closing||closed||renaming||!methods.includes(method))throw Error('Work read unavailable.');
   // Unversioned Work reads can repair library metadata; this owner never writes it.
   if(method==='work.document.read'&&(!Number.isSafeInteger(params.revision)||params.revision<0))throw Error('Choose the saved document revision from the library.');
   let librarySerial,scope;
   if(method==='work.library.read'){
    scope=JSON.stringify([params.query??'',params.kind??'',params.sort??'updated',params.pageSize??100]);
    if(!params.cursor){await revokeEditor();clearExport();selected=null;issued.clear();issuedRevision=null;issuedScope=scope;selection++;}
    else if(scope!==issuedScope||params.revision!==issuedRevision)throw Error('Work query changed.');
    librarySerial=selection;
   }
   await binding.assertCurrent();if(closing||closed||method==='work.library.read'&&librarySerial!==selection)throw Error('Work read unavailable.');
   const result=await adapter.request({...grant,requestId:`ordinary-work-read-${++sequence}`},method,params);
   await binding.assertCurrent();if(closing||closed||work.getState().error)throw Error('Work read became unavailable.');
   if(method==='work.library.read'){
    if(librarySerial!==selection||scope!==issuedScope)throw Error('Work query changed.');
    if(!params.cursor)issuedRevision=result.revision;
    if(result.revision!==issuedRevision||issued.size+result.items.length>500)throw Error('Work library selection changed.');
    for(const item of result.items)issued.set(item.id,item);
   }
   return result;
  }
  let pendingDocument=null,openGeneration=0;
  async function finishDocument({token,editableParagraphs,moreText,moreParagraphs,retainedPreview}){
   const grant=pendingDocument;
   if(!grant||grant.token!==token||Date.now()>=grant.expires)throw Error('Saved document selection expired.');
   pendingDocument=null;
   if(retainedPreview===true)return grant.retained();
   if(typeof moreText!=='boolean'||typeof moreParagraphs!=='boolean'||!Array.isArray(editableParagraphs)||editableParagraphs.length>10||moreParagraphs&&editableParagraphs.length!==10)throw Error('Invalid native paragraph page.');
   const seen=new Set();let previous=0;
   for(const row of editableParagraphs){
    if(!row||Object.keys(row).sort().join(',')!=='blockId,position,text'||typeof row.blockId!=='string'||!row.blockId||row.blockId.length>200||/[\u0000-\u001f]/.test(row.blockId)||seen.has(row.blockId)||typeof row.text!=='string'||Buffer.byteLength(row.text)>4000||/[\u0000-\u001f\u007f-\u009f]/.test(row.text)||!Number.isInteger(row.position)||row.position<=previous||row.position>5000)throw Error('Invalid native paragraph page.');
    seen.add(row.blockId);previous=row.position;
   }
   return grant.finish(editableParagraphs,moreText,moreParagraphs);
  }
  async function open(itemId,libraryRevision,documentRevision,cursor,paragraphCursor,nativeDocument=false,expectedSnapshot){
   const generation=++openGeneration;pendingDocument=null;
   if((cursor!==undefined||paragraphCursor!==undefined)&&previewSession?.retainedSnapshot){expectedSnapshot=previewSession.retainedSnapshot;nativeDocument=false;}
   if(renaming)throw Error('Work read unavailable.');
   let pageIndex=0,paragraphPage=0,slidePosition=null,modeEpoch;
   if(paragraphCursor!==undefined){
    if(cursor!==undefined||typeof paragraphCursor!=='string'||paragraphCursor.length>100||!previewSession||previewSession.serial!==selection||previewSession.itemId!==itemId||previewSession.libraryRevision!==libraryRevision||previewSession.documentRevision!==documentRevision||!previewSession.paragraphTokens.has(paragraphCursor))throw Error('Work paragraph page changed.');
    pageIndex=previewSession.pageIndex;paragraphPage=previewSession.paragraphTokens.get(paragraphCursor);
   }else if(cursor!==undefined){
    if(typeof cursor!=='string'||cursor.length>100||!previewSession||previewSession.serial!==selection||previewSession.itemId!==itemId||previewSession.libraryRevision!==libraryRevision||previewSession.documentRevision!==documentRevision||!previewSession.tokens.has(cursor))throw Error('Work preview page changed.');
    const position=previewSession.tokens.get(cursor);if(typeof position==='object'){slidePosition=position;modeEpoch=previewSession.modeEpoch;if(position.epoch!==modeEpoch||position.fromMode!==previewSession.mode)throw Error('Slide preview changed.');}else pageIndex=position;
   }else{await revokeEditor();clearExport();selected=null;selection++;previewSession=null;}
   const item=issued.get(itemId),serial=selection;
   if(!item||issuedRevision!==libraryRevision)throw Error('Work selection changed.');
   const legacy=documentRevision===null&&item.documentVersion===undefined&&item.documentRevision===undefined&&['dashboard','motion','document','slides'].includes(item.kind);
   if(!legacy&&(item.documentVersion!==2||item.documentRevision!==documentRevision||!Number.isSafeInteger(documentRevision)))throw Error('Work selection changed.');
   const current=()=>{if(closing||closed||generation!==openGeneration||serial!==selection||issuedRevision!==libraryRevision||issued.get(itemId)!==item||modeEpoch!==undefined&&previewSession?.modeEpoch!==modeEpoch)throw Error('Work selection changed.');};
   const fullSizeDocument=item.kind==='document'||item.kind==='slides';
   const sourceLimit=fullSizeDocument?WORK_LIMITS.maxDocumentBytes:1024*1024;
   let text,notice,sourceHash,libraryHash=expectedSnapshot?.libraryHash,snapshotRef,editableParagraphs=[],slideDocument;
   const verify=async()=>{
    await binding.assertCurrent();const state=work.getState(),actual=state.items.find(row=>row.id===itemId);if(state.error||adapter.currentRevision()!==libraryRevision||actual?.id!==itemId||actual.kind!==item.kind||actual.documentVersion!==item.documentVersion||actual.documentRevision!==item.documentRevision)throw Error('Work library changed.');current();
    const bytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),manifest=JSON.parse(bytes.toString('utf8')),stamp=createHash('sha256').update(bytes).digest('hex');
    if(manifest?.version!==1||!Array.isArray(manifest.items)||manifest.items.length!==state.items.length||manifest.items.length>MAX_WORK_ITEMS)throw Error('Work library changed.');
    const live=new Map(state.items.map(row=>[row.id,JSON.stringify(row)]));if(live.size!==state.items.length||manifest.items.some(row=>{if(!row?.item||live.get(row.item.id)!==JSON.stringify(row.item))return true;live.delete(row.item.id);return false;})||live.size||libraryHash!==undefined&&libraryHash!==stamp||(cursor!==undefined||paragraphCursor!==undefined)&&previewSession.libraryHash!==stamp)throw Error('Work library changed.');libraryHash=stamp;
    if(!legacy){const key=createHash('sha256').update(itemId).digest('hex'),pointer=JSON.parse((await readOwnedWorkFile(data,['documents',key,'revisions.json'],2*1024*1024)).toString('utf8'));if(pointer?.version!==1||pointer.itemId!==itemId||pointer.head!==documentRevision||!Array.isArray(pointer.history)||pointer.history.at(-1)?.revision!==documentRevision)throw Error('Work document revision changed.');
     if((nativeDocument||expectedSnapshot)&&item.kind==='document'){const entry=validatePointer(pointer,itemId).history.at(-1);snapshotRef={sha256:entry.hash,bytes:entry.bytes};if(expectedSnapshot&&(entry.hash!==expectedSnapshot.sha256||entry.bytes!==expectedSnapshot.bytes))throw Error('Saved document changed.');}
    }
    else if(sourceHash!==undefined){const bytes=await readOwnedWorkFile(data,['artifacts',itemId+'.json'],512*1024),artifact=validateArtifact(JSON.parse(bytes.toString('utf8')));if(createHash('sha256').update(JSON.stringify(artifact)).digest('hex')!==sourceHash)throw Error('Work output changed.');}
    await binding.assertCurrent();current();if(!(nativeDocument&&!legacy&&item.kind==='document'))selected={itemId,libraryRevision,documentRevision,serial,manifestHash:libraryHash};
   };
   if(nativeDocument&&!legacy&&item.kind==='document'){
    await verify();
    const {sha256,bytes}=snapshotRef,token=randomUUID();
    if((cursor!==undefined||paragraphCursor!==undefined)&&previewSession.hash!==sha256)throw Error('Saved document changed.');
    selected=null;
    pendingDocument={token,expires:Date.now()+30000,async retained(){
     current();if(cursor!==undefined||paragraphCursor!==undefined)throw Error('Saved document page changed.');
     return open(itemId,libraryRevision,documentRevision,undefined,undefined,false,{sha256,bytes,libraryHash});
    },async finish(chosen,moreText,moreParagraphs){
     await verify();
     if(snapshotRef.sha256!==sha256||snapshotRef.bytes!==bytes){selected=null;throw Error('Saved document changed.');}
     if(cursor===undefined&&paragraphCursor===undefined)previewSession={itemId,libraryRevision,documentRevision,serial,hash:sha256,libraryHash,pageIndex,tokens:new Map(),byPage:new Map(),paragraphTokens:new Map(),paragraphByPage:new Map()};
     if(previewSession.hash!==sha256||previewSession.serial!==serial){selected=null;throw Error('Saved preview changed.');}
     const issue=(index,byPage,tokens)=>{let id=byPage.get(index);if(!id){id=randomUUID();byPage.set(index,id);tokens.set(id,index);}return id;};
     const textToken=index=>issue(index,previewSession.byPage,previewSession.tokens);
     const paragraphToken=index=>issue(index,previewSession.paragraphByPage,previewSession.paragraphTokens);
     previewSession.pageIndex=pageIndex;selected={itemId,libraryRevision,documentRevision,serial,manifestHash:libraryHash,nativeSnapshot:{sha256,bytes},editableParagraphs:chosen};
     return {itemId,libraryRevision,documentRevision,...(pageIndex||moreText?{pageIndex:pageIndex+1,previousCursor:pageIndex?textToken(pageIndex-1):null,nextCursor:moreText?textToken(pageIndex+1):null}:{}),
      ...(chosen.length?{previousParagraphCursor:paragraphPage?paragraphToken(paragraphPage-1):null,nextParagraphCursor:moreParagraphs?paragraphToken(paragraphPage+1):null}:{})};
    }};
    return {nativeDocument:{token,itemId,libraryRevision,documentRevision,sha256,bytes,pageIndex,paragraphPage}};
   }
   if(legacy){
    await verify();const artifact=await work.getArtifact(itemId);await verify();
    if(artifact&&artifact.kind!==item.kind)throw Error('Work output changed.');
    const source=JSON.stringify(artifact);if(Buffer.byteLength(source)>1024*1024)throw Error('Work output exceeds preview capacity.');if(artifact)sourceHash=createHash('sha256').update(source).digest('hex');
    ({text,notice}=legacyWorkPreview(artifact));
   }else{
   await verify();let result=await read('work.document.read',{itemId,revision:documentRevision});current();if(result.revision!==documentRevision||fullSizeDocument&&result.recovered)throw Error('Work document revision changed.');
   let document=result.document;
   if(!document&&result.handle){
    if(!Number.isSafeInteger(result.totalBytes)||result.totalBytes>sourceLimit){adapter.discardRead(grant,result.handle);await verify();return {itemId,libraryRevision,documentRevision,text:null,notice:'This saved document is too large to preview here.'};}
    let cursor=0,parts=[];do{const chunk=await read('work.document.readChunk',{handle:result.handle,cursor});current();if(chunk.revision!==documentRevision||typeof chunk.text!=='string')throw Error('Work document changed.');parts.push(chunk.text);const next=chunk.nextCursor;if(next!==null&&(!Number.isSafeInteger(next)||next<=cursor))throw Error('Invalid Work document chunk.');cursor=next;}while(cursor!==null);
    const bytes=Buffer.from(parts.join(''));if(bytes.length!==result.totalBytes||createHash('sha256').update(bytes).digest('hex')!==result.sha256)throw Error('Work document incomplete.');document=JSON.parse(bytes.toString('utf8'));
   }
   if(result.revision!==documentRevision||document?.id!==itemId||document?.version!==2||document?.revision!==documentRevision||document.kind!==item.kind)throw Error('Work document revision changed.');
   const source=JSON.stringify(document);if(Buffer.byteLength(source)>sourceLimit){await verify();return {itemId,libraryRevision,documentRevision,text:null,notice:'This saved document is too large to preview here.'};}sourceHash=createHash('sha256').update(source).digest('hex');
   await verify();
   if(document.kind==='document'){
    ({text,notice}=documentPreview(document.data));
    editableParagraphs=document.data.blocks.flatMap((b,index)=>b.type==='paragraph'&&typeof b.id==='string'&&b.id.length<=200&&!/[\u0000-\u001f]/.test(b.id)&&b.runs.length===1&&typeof b.runs[0].text==='string'&&Buffer.byteLength(b.runs[0].text)<=4000&&!/[\u0000-\u001f\u007f-\u009f]/.test(b.runs[0].text)?[{blockId:b.id,text:b.runs[0].text,position:index+1}]:[]);
   }else if(document.kind==='slides'){slideDocument=document;}else {
    ({text,notice}=creativeWorkPreview(document));
   }
   }
   if(slideDocument){
    if(paragraphCursor!==undefined)throw Error('Slide preview changed.');
    if(cursor!==undefined){if(!slidePosition||previewSession.hash!==sourceHash)throw Error('Slide preview changed.');}
    else previewSession={itemId,libraryRevision,documentRevision,serial,hash:sourceHash,libraryHash,mode:'content',modeEpoch:0,issuedCount:0,tokens:new Map(),byPosition:new Map()};
    const slides=slideDocument.data.slides,pos=slidePosition??{slide:0,part:0,offset:0,mode:'content'};
    if(!Number.isSafeInteger(pos.slide)||pos.slide<0||pos.slide>=slides.length||!Number.isSafeInteger(pos.part)||pos.part<0||!Number.isSafeInteger(pos.offset)||pos.offset<0)throw Error('Slide preview changed.');
    if(!['content','notes'].includes(pos.mode))throw Error('Slide preview changed.');
    if(pos.mode!==previewSession.mode){previewSession.mode=pos.mode;previewSession.modeEpoch++;previewSession.tokens.clear();previewSession.byPosition.clear();}
    modeEpoch=previewSession.modeEpoch;
    const slide=slides[pos.slide],projection=slideWorkPreview(slideDocument,pos.slide,pos.mode),body=projection.text;
    if(pos.offset>body.length)throw Error('Slide preview changed.');
    const page=utf8Prefix(body.slice(pos.offset),50000),end=pos.offset+page.length;
    const issue=(slideIndex,part,offset,mode=pos.mode)=>{const key=`${mode}:${slideIndex}:${part}:${offset}`;let token=previewSession.byPosition.get(key);if(!token){if(previewSession.issuedCount++>=20000)throw Error('Slide preview capacity.');token=randomUUID();previewSession.byPosition.set(key,token);previewSession.tokens.set(token,{slide:slideIndex,part,offset,mode,fromMode:pos.mode,epoch:modeEpoch});}return token;};
    const offsets=previewSession.slideOffsets??=new Map();let slideOffsets=offsets.get(`${pos.mode}:${pos.slide}`);if(!slideOffsets){slideOffsets=[0];offsets.set(`${pos.mode}:${pos.slide}`,slideOffsets);}if(slideOffsets[pos.part]!==pos.offset)throw Error('Slide preview changed.');
    if(end<body.length){if(slideOffsets[pos.part+1]!==undefined&&slideOffsets[pos.part+1]!==end)throw Error('Slide preview changed.');slideOffsets[pos.part+1]=end;}
    await verify();return {itemId,libraryRevision,documentRevision,text:page,notice:projection.notice,slideMode:pos.mode,toggleSlideModeCursor:issue(pos.slide,0,0,pos.mode==='content'?'notes':'content'),slideId:slide.id,slideIndex:pos.slide+1,slideTotal:slides.length,previousSlideCursor:pos.slide?issue(pos.slide-1,0,0):null,nextSlideCursor:pos.slide+1<slides.length?issue(pos.slide+1,0,0):null,...(pos.part||end<body.length?{pageIndex:pos.part+1,previousCursor:pos.part?issue(pos.slide,pos.part-1,slideOffsets[pos.part-1]):null,nextCursor:end<body.length?issue(pos.slide,pos.part+1,end):null}:{})};
   }
   if(text===null){if(cursor!==undefined)throw Error('Work preview changed.');return {itemId,libraryRevision,documentRevision,text,notice};}
   const projectionLimit=!legacy&&item.kind==='document'?WORK_LIMITS.maxDocumentBytes:2*1024*1024;
   if(Buffer.byteLength(text)>projectionLimit)throw Error('Work preview exceeds capacity.');
   const hash=createHash('sha256').update(sourceHash).update('\0').update(text).digest('hex');
   if(cursor!==undefined||paragraphCursor!==undefined){if(previewSession.hash!==hash)throw Error('Work preview changed.');}
   else previewSession={itemId,libraryRevision,documentRevision,serial,hash,libraryHash,retainedSnapshot:expectedSnapshot,offsets:[0],tokens:new Map(),byPage:new Map(),pageIndex:0,paragraphTokens:new Map(),paragraphByPage:new Map()};
   const start=previewSession.offsets[pageIndex];if(!Number.isSafeInteger(start)||start<0||start>text.length)throw Error('Work preview page changed.');
   const page=utf8Prefix(text.slice(start),50000),end=start+page.length;
   const issue=(index,offset)=>{if(index>=Math.ceil(projectionLimit/(50000-3)))throw Error('Work preview page capacity.');const existing=previewSession.offsets[index];if(existing!==undefined&&existing!==offset)throw Error('Work preview page changed.');previewSession.offsets[index]=offset;let token=previewSession.byPage.get(index);if(!token){token=randomUUID();previewSession.byPage.set(index,token);previewSession.tokens.set(token,index);}return token;};
   await verify();previewSession.pageIndex=pageIndex;
   if(!Number.isSafeInteger(paragraphPage)||paragraphPage<0||paragraphPage>499||paragraphPage*10>=editableParagraphs.length&&paragraphPage!==0)throw Error('Work paragraph page changed.');
   const chosen=editableParagraphs.slice(paragraphPage*10,paragraphPage*10+10);selected.editableParagraphs=chosen;
   const paragraphIssue=index=>{let token=previewSession.paragraphByPage.get(index);if(!token){token=randomUUID();previewSession.paragraphByPage.set(index,token);previewSession.paragraphTokens.set(token,index);}return token;};
   const paragraphInfo=chosen.length?{editableParagraphs:chosen,previousParagraphCursor:paragraphPage?paragraphIssue(paragraphPage-1):null,nextParagraphCursor:(paragraphPage+1)*10<editableParagraphs.length?paragraphIssue(paragraphPage+1):null}:{};
   if(pageIndex===0&&end===text.length)return {itemId,libraryRevision,documentRevision,text:page,notice,...paragraphInfo};
   return {itemId,libraryRevision,documentRevision,text:page,notice,...paragraphInfo,pageIndex:pageIndex+1,previousCursor:pageIndex?issue(pageIndex-1,previewSession.offsets[pageIndex-1]):null,nextCursor:end<text.length?issue(pageIndex+1,end):null};
  }
  async function mutate({itemId,libraryRevision,documentRevision,title,blockId,originalText,text},edit=false,stage){
   const rejected=()=>Object.assign(Error('Work rename was not admitted.'),{code:'rejected'});
   if(typeof binding.assertWorkMutation!=='function'||typeof binding.publishWorkFile!=='function'||closing||closed||renaming||renameUnknown||(!edit&&(typeof title!=='string'||title!==title.trim()||!title||title.length>240||/[\u0000-\u001f]/.test(title)))||(edit&&(typeof blockId!=='string'||typeof originalText!=='string'||typeof text!=='string'||Buffer.byteLength(text)>4000||/[\u0000-\u001f\u007f-\u009f]/.test(text))))throw rejected();
   const item=issued.get(itemId),serial=selection;
   if(!item||issuedRevision!==libraryRevision||item.documentVersion!==2||item.documentRevision!==documentRevision||!Number.isSafeInteger(documentRevision)||!selected||selected.itemId!==itemId||selected.libraryRevision!==libraryRevision||selected.documentRevision!==documentRevision||selected.serial!==serial||edit&&(!selected.editableParagraphs?.some(p=>p.blockId===blockId&&p.text===originalText)))throw rejected();
   const nativeSource=edit&&typeof stage==='function'?selected.nativeSnapshot:null;
   await revokeEditor();if(closing||closed||renaming||selection!==serial||issued.get(itemId)!==item)throw rejected();clearExport();renaming=true;let dispatched=false,owner;
   const verifyLibrary=async(expectedTitle,expectedRevision)=>{
    const state=work.getState(),actual=state.items.find(row=>row.id===itemId),bytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),manifest=JSON.parse(bytes.toString('utf8'));
    if(expectedRevision===documentRevision && createHash('sha256').update(bytes).digest('hex')!==selected.manifestHash)throw rejected();
    const persisted=manifest?.items?.find(row=>row?.item?.id===itemId)?.item;
    if(manifest?.version!==1||!Array.isArray(manifest.items)||manifest.items.length!==state.items.length||manifest.items.length>MAX_WORK_ITEMS||!actual||JSON.stringify(actual)!==JSON.stringify(persisted)||actual.title!==expectedTitle||actual.documentRevision!==expectedRevision)throw Error('Work library publication changed.');
    const key=createHash('sha256').update(itemId).digest('hex'),pointer=JSON.parse((await readOwnedWorkFile(data,['documents',key,'revisions.json'],2*1024*1024)).toString('utf8'));if(pointer?.version!==1||pointer.itemId!==itemId||pointer.head!==expectedRevision||!Array.isArray(pointer.history)||pointer.history.at(-1)?.revision!==expectedRevision)throw Error('Work document publication changed.');
    return manifest;
   };
   try{
    await binding.assertCurrent();await binding.assertWorkMutation();
    if(closing||closed||serial!==selection||issued.get(itemId)!==item||adapter.currentRevision()!==libraryRevision)throw rejected();
    const reviewedManifest=await verifyLibrary(item.title,documentRevision);
    // Native staging checks the immutable document within the journal queue.
    // Other writers still use their original preimage and operation validator.
    let current,expectedData;
    if(!nativeSource){
     current=await work.readWorkDocument(itemId,{revision:documentRevision});if(current.recovered||current.revision!==documentRevision||current.document?.title!==item.title||current.document?.id!==itemId)throw rejected();
     if(edit){if(current.document.kind!=='document')throw rejected();expectedData=structuredClone(current.document.data);const block=expectedData.blocks.find(b=>b.id===blockId);if(!block||block.type!=='paragraph'||block.runs.length!==1||block.runs[0].text!==originalText)throw rejected();block.runs[0].text=text;if(Buffer.byteLength(JSON.stringify({...current.document,data:expectedData}))>WORK_LIMITS.maxDocumentBytes)throw rejected();}
    }
    await binding.assertCurrent();await binding.assertWorkMutation();if(serial!==selection||adapter.currentRevision()!==libraryRevision)throw rejected();
    if(!edit)owner=adapter.registerOwner({ownerId:`ordinary-work-rename-${++sequence}`,role:'native',methods:['work.item.command'],commands:['rename']});
    publicationState={itemId,expectedRevision:documentRevision,revision:null,index:0,manifestHash:selected.manifestHash};dispatched=true;
    const result=await work.withOwnedPublication({itemId,expectedRevision:documentRevision},()=>nativeSource
     ?work.commitNativeWorkParagraph({itemId,title:item.title,expectedRevision:documentRevision,source:nativeSource,blockId,originalText,text,stage:async params=>{await binding.assertCurrent();await binding.assertWorkMutation();if(selection!==serial||adapter.currentRevision()!==libraryRevision)throw rejected();return stage(params);}})
     :edit
     ?work.commitWorkEdit({itemId,expectedRevision:documentRevision,operations:[{type:'replaceData',data:expectedData}]})
     :adapter.request({...owner,requestId:`ordinary-work-rename-${++sequence}`},'work.item.command',{type:'rename',itemId,expectedRevision:documentRevision,title}),reviewedManifest);
    if(result?.handle)adapter.discardRead(owner,result.handle);
    if(publicationState.index!==5||result?.warning||!Number.isSafeInteger(result?.revision)||result.revision<=documentRevision)throw Error('Work rename publication incomplete.');
    await binding.assertWorkMutation();const saved=await work.readWorkDocument(itemId,{revision:result.revision});
    if(saved.recovered||saved.revision!==result.revision||saved.document?.id!==itemId||saved.document?.title!==(edit?item.title:title)||saved.document?.revision!==result.revision)throw Error('Work rename postimage unavailable.');
    if(nativeSource){if(!isDeepStrictEqual(saved.document,result.document))throw Error('Authored Work document postimage changed.');}
    else if(edit){const expected=structuredClone(current.document);expected.data=expectedData;expected.revision=result.revision;expected.updatedAt=saved.document.updatedAt;if(!isDeepStrictEqual(saved.document,expected))throw Error('Work document postimage changed.');}
    const savedManifest=await verifyLibrary(edit?item.title:title,result.revision);
    const expectedRow=reviewedManifest.items.find(row=>row.item.id===itemId);
    Object.assign(expectedRow.item,{title:saved.document.title,updatedAt:saved.document.updatedAt,documentRevision:result.revision});
    if(!isDeepStrictEqual(savedManifest,reviewedManifest))throw Error('Work library postimage changed.');
    await binding.assertCurrent();await binding.assertWorkMutation();
    issued.clear();issuedRevision=null;selected=null;selection++;
    return {status:'confirmed',itemId,libraryRevision,previousRevision:documentRevision,documentRevision:result.revision,...(edit?{blockId,text}:{title})};
   }catch(error){if(dispatched&&(!nativeSource||publicationState?.attempted)){renameUnknown=true;throw Object.assign(Error('Work rename outcome is unknown.'),{code:'unknown'});}throw rejected();}
   finally{if(owner)adapter.revokeOwner(owner.ownerId);publicationState=null;renaming=false;}
  }
  const rename=params=>mutate(params,false);
  const editParagraph=(params,stage)=>mutate(params,true,stage);
  async function getAssetStore(){
   if(!assetStore){const {decodeNativeWorkRaster}=await import('./native-work-raster.mjs');assetStore=createWorkAssetStore({rootDir:path.join(data,'studio','assets'),decodeImage:input=>decodeNativeWorkRaster(input)});await assetStore.initialize();}
   return assetStore;
  }
  const OFFICE_IMPORT_LIMIT=32*1024*1024,OFFICE_CHUNK_LIMIT=32*1024;
  async function officeImport(params={}){
   const bad=()=>Object.assign(Error('Office import was not admitted.'),{code:'rejected'}),keys=Object.keys(params).sort().join(',');
   if(closing||closed||renaming||renameUnknown||!params||typeof params!=='object'||Array.isArray(params))throw bad();
   await binding.assertCurrent();
   if(params.phase==='begin'){
    if(keys!=='byteLength,fileName,phase,sha256'||officeTransfer||officeReviews.size||typeof params.fileName!=='string'||params.fileName.length>255||/[\\/\u0000-\u001f]/.test(params.fileName)||!/^.+\.(docx|pptx)$/i.test(params.fileName)||!Number.isSafeInteger(params.byteLength)||params.byteLength<1||params.byteLength>OFFICE_IMPORT_LIMIT||typeof params.sha256!=='string'||!/^[a-f0-9]{64}$/.test(params.sha256))throw bad();
    officeTransfer={transferId:randomUUID(),fileName:params.fileName,byteLength:params.byteLength,sha256:params.sha256,offset:0,bytes:Buffer.alloc(params.byteLength)};return {transferId:officeTransfer.transferId};
   }
   if(params.phase==='chunk'){
    if(keys!=='data,offset,phase,transferId'||!officeTransfer||params.transferId!==officeTransfer.transferId||params.offset!==officeTransfer.offset||typeof params.data!=='string'||params.data.length>Math.ceil(OFFICE_CHUNK_LIMIT/3)*4||!/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(params.data))throw bad();
    const bytes=Buffer.from(params.data,'base64');if(!bytes.length||bytes.length>OFFICE_CHUNK_LIMIT||bytes.toString('base64')!==params.data||officeTransfer.offset+bytes.length>officeTransfer.byteLength)throw bad();bytes.copy(officeTransfer.bytes,officeTransfer.offset);officeTransfer.offset+=bytes.length;return {nextOffset:officeTransfer.offset};
   }
   if(params.phase==='finish'){
    if(keys!=='phase,transferId'||!officeTransfer||params.transferId!==officeTransfer.transferId||officeTransfer.offset!==officeTransfer.byteLength)throw bad();
    const transfer=officeTransfer;officeTransfer=null;try{
     if(createHash('sha256').update(transfer.bytes).digest('hex')!==transfer.sha256)throw bad();
     const id=randomUUID(),isDocx=/\.docx$/i.test(transfer.fileName),parsed=isDocx?await importDocx({bytes:transfer.bytes,name:transfer.fileName,id}):await importPptx({bytes:transfer.bytes,name:transfer.fileName,id});
     const title=parsed.document.title,warnings=[...(parsed.report.limitations??[]).map(message=>`Limitation: ${message}`),...parsed.report.warnings.map(w=>`${w.surfaceId||'Document'}: ${w.message}`)];
     if(!title||title.length>240||title!==title.trim()||warnings.length>100||warnings.some(w=>Buffer.byteLength(w)>2000))throw Error('Office import review exceeds the native review limits.');
     const reviewToken=randomUUID();officeReviews.set(reviewToken,{reviewToken,fileName:transfer.fileName,byteLength:transfer.byteLength,sha256:transfer.sha256,document:parsed.document,assetPayloads:parsed.assetPayloads,report:parsed.report,consumed:false});
     transfer.bytes.fill(0);return {reviewToken,kind:parsed.document.kind,title,fileName:transfer.fileName,byteLength:transfer.byteLength,sha256:transfer.sha256,warnings};
    }catch(error){transfer.bytes.fill(0);throw Object.assign(Error(String(error?.message||'Office import failed.').slice(0,240)),{code:'rejected'});}
   }
   if(params.phase==='cancel'){
    if(keys==='phase,transferId'){if(officeTransfer&&params.transferId===officeTransfer.transferId){officeTransfer.bytes.fill(0);officeTransfer=null;}return {cancelled:true};}
    if(keys==='phase,reviewToken'&&typeof params.reviewToken==='string'){const review=officeReviews.get(params.reviewToken);if(!review)throw bad();for(const payload of review.assetPayloads??[])payload.bytes?.fill(0);officeReviews.delete(params.reviewToken);return {cancelled:true};}
    throw bad();
   }
   throw bad();
  }
  async function create({kind,title,templateId,templateRevision:requestedTemplateRevision,reviewToken}={}){
   const rejected=()=>Object.assign(Error('Work creation was not admitted.'),{code:'rejected'});
   const importing=reviewToken!==undefined,office=importing?officeReviews.get(reviewToken):null;
   if(typeof binding.assertWorkMutation!=='function'||typeof binding.publishWorkFile!=='function'||closing||closed||renaming||renameUnknown||importing&&(!office||office.consumed||typeof reviewToken!=='string'||reviewToken.length>200||kind!==undefined||title!==undefined||templateId!==undefined||requestedTemplateRevision!==undefined)||!importing&&(!['document','slides','motion','video','design','image'].includes(kind)||typeof title!=='string'||title!==title.trim()||!title||title.length>240||/[\u0000-\u001f]/.test(title)||templateId!==undefined&&(typeof templateId!=='string'||typeof requestedTemplateRevision!=='string'||requestedTemplateRevision!==templateRevision||!templateIssued.has(templateId))))throw rejected();
   if(importing)office.consumed=true;
   let candidate,createKind=importing?office.document.kind:kind,createTitle=importing?office.document.title:title,assetBatch=null;
   try{
    await binding.assertCurrent();await binding.assertWorkMutation();
    if(importing)candidate=structuredClone(office.document);
    else if(templateId!==undefined){
     const item=templateIssued.get(templateId);if(!item)throw rejected();
     const snapshot=await templateSnapshot(data,templateId);if(snapshot.revision!==requestedTemplateRevision||snapshot.selectedTemplate?.kind!==kind)throw rejected();
     const template=snapshot.selectedTemplate;if(!template?.document)throw Error('This template has no editable document.');
     candidate=await instantiateWorkTemplate(template,{title,copyAsset:async(asset,{itemId})=>{
      const store=await getAssetStore();return store.copy({sourceItemId:template.document.id,itemId,assetId:asset.id,hash:asset.hash});
     }});
     if(candidate.kind!==kind)throw rejected();
    }else candidate=createWorkDocument(kind,{title});
   }catch(error){if(error?.code==='rejected')throw error;throw rejected();}
   await revokeEditor();clearExport();selection++;issued.clear();issuedRevision=null;selected=null;assetCursors.clear();assetPreviews.clear();
   const manifestBytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES).catch(error=>error.code==='ENOENT'?null:Promise.reject(error));
   const manifest=manifestBytes?JSON.parse(manifestBytes.toString('utf8')):{version:1,activeId:null,items:[]};
   if(manifest?.version!==1||!Array.isArray(manifest.items)||manifest.items.length>=MAX_WORK_ITEMS||manifest.items.some(row=>row?.item?.id===candidate.id))throw rejected();
   if(importing){
    try{const store=await getAssetStore();assetBatch=await store.importFreshBatch({itemId:candidate.id,payloads:office.assetPayloads});const assetIds=new Map(),storedAssets=assetBatch.assets;for(let index=0;index<office.assetPayloads.length;index++)assetIds.set(office.assetPayloads[index].asset.id,storedAssets[index].id);
     const remap=value=>{if(!value||typeof value!=='object')return;if(Array.isArray(value)){for(const item of value)remap(item);return;}for(const [key,child]of Object.entries(value)){if(key==='assetId'&&typeof child==='string'&&assetIds.has(child))value[key]=assetIds.get(child);else remap(child);}};
     remap(candidate.data);candidate.assets=candidate.assets.map(asset=>{const index=office.assetPayloads.findIndex(payload=>payload.asset.id===asset.id);if(index<0)throw Error('Imported Office asset is unavailable.');return storedAssets[index];});candidate=validateWorkDocument(candidate);
    }catch(error){if(assetBatch){try{await assetBatch.rollback();}catch(cleanup){office.consumed=true;for(const payload of office.assetPayloads??[])payload.bytes?.fill(0);officeReviews.delete(reviewToken);throw Object.assign(Error('Office asset cleanup outcome is unknown.'),{code:'unknown',cause:cleanup});}}throw error;}
   }
   const serial=selection,manifestHash=manifestBytes?createHash('sha256').update(manifestBytes).digest('hex'):null;
   renaming=true;publicationState={itemId:candidate.id,expectedRevision:0,revision:null,index:0,manifestHash,create:true};
   try{
    const result=await work.withOwnedPublication({itemId:candidate.id,expectedRevision:0,create:true},()=>work.createDocument({kind:createKind,title:createTitle,document:candidate}),manifest);
    if(publicationState.index!==4||result?.itemId!==candidate.id||result.revision!==0||!result.document||result.document.id!==candidate.id)throw Error('Incomplete Work creation publication.');
    await binding.assertCurrent();await binding.assertWorkMutation();
    const saved=await work.readWorkDocument(candidate.id,{revision:0});if(saved.recovered||saved.revision!==0||!isDeepStrictEqual(saved.document,result.document))throw Error('Created Work item could not be verified.');
    const afterBytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),after=JSON.parse(afterBytes.toString('utf8'));
    const row=after.items.find(entry=>entry?.item?.id===candidate.id)?.item;
    if(!row||row.kind!==createKind||row.documentVersion!==2||row.documentRevision!==0||row.title!==result.document.title||serial!==selection)throw Error('Created Work library row could not be verified.');
    await assetBatch?.commit();
    issued.clear();issuedRevision=null;selected=null;if(importing){for(const payload of office.assetPayloads??[])payload.bytes?.fill(0);officeReviews.delete(reviewToken);}
    return {status:'created',itemId:candidate.id,kind:createKind,title:result.document.title,documentRevision:0,libraryRevision:String(adapter.currentRevision())};
   }catch(error){if(importing&&publicationState?.index){for(const payload of office.assetPayloads??[])payload.bytes?.fill(0);officeReviews.delete(reviewToken);}else if(importing){try{await assetBatch?.rollback();office.consumed=false;}catch(cleanup){renameUnknown=true;for(const payload of office.assetPayloads??[])payload.bytes?.fill(0);officeReviews.delete(reviewToken);throw Object.assign(Error('Office asset cleanup outcome is unknown.'),{code:'unknown',cause:cleanup});}}if(publicationState?.index)renameUnknown=true;throw Object.assign(Error(publicationState?.index?'Work creation outcome is unknown.':'Work creation was not completed.'),{code:publicationState?.index?'unknown':'rejected'});}
   finally{publicationState=null;renaming=false;}
  }
  async function assetDocument(itemId,documentRevision,kind,verify){
   const result=await read('work.document.read',{itemId,revision:documentRevision});await verify();if(result.revision!==documentRevision)throw Error('Saved document changed.');let document=result.document;
   if(!document&&result.handle){
    if(!Number.isSafeInteger(result.totalBytes)||result.totalBytes>WORK_LIMITS.maxDocumentBytes){adapter.discardRead(grant,result.handle);throw Error('Saved document exceeds asset read capacity.');}
    let cursor=0,parts=[];do{const chunk=await read('work.document.readChunk',{handle:result.handle,cursor});await verify();if(chunk.revision!==documentRevision||typeof chunk.text!=='string')throw Error('Saved document changed.');parts.push(chunk.text);const next=chunk.nextCursor;if(next!==null&&(!Number.isSafeInteger(next)||next<=cursor))throw Error('Invalid saved document chunk.');cursor=next;}while(cursor!==null);
    const bytes=Buffer.from(parts.join(''));if(bytes.length!==result.totalBytes||createHash('sha256').update(bytes).digest('hex')!==result.sha256)throw Error('Saved document incomplete.');document=JSON.parse(bytes.toString('utf8'));
   }
   if(document?.id!==itemId||document?.version!==2||document?.revision!==documentRevision||document.kind!==kind||!Array.isArray(document.assets)||document.assets.length>WORK_LIMITS.maxAssets)throw Error('Saved asset document mismatch.');return document;
  }
  async function verifiedRaster(itemId,asset,verify,maxBytes=512*1024){
   if(!/^[a-zA-Z0-9_-]{1,128}$/.test(itemId)||!/^[a-f0-9]{64}$/.test(asset.hash)||!Number.isSafeInteger(asset.bytes)||asset.bytes<12||asset.bytes>maxBytes)throw Error('Asset unavailable.');
   const ext=asset.mediaType==='image/png'?'png':asset.mediaType==='image/jpeg'?(asset.storageRef.endsWith('.jpeg')?'jpeg':'jpg'):asset.mediaType==='image/webp'?'webp':null;
   if(!ext||asset.storageRef!==`originals/${asset.hash}.${ext}`)throw Error('Unsupported saved image.');
   const base=['studio','assets',itemId,'assets'],catalog=JSON.parse((await readOwnedWorkFile(data,[...base,'catalog.json'],8*1024*1024)).toString('utf8'));
   const catalogRows=[...(Array.isArray(catalog?.assets)?catalog.assets:[]),...(Array.isArray(catalog?.history)?catalog.history:[])];
   if(catalog.version!==1||catalogRows.length>8192||!catalogRows.some(row=>row.id===asset.id&&row.hash===asset.hash&&row.storageRef===asset.storageRef&&row.bytes===asset.bytes&&row.mediaType===asset.mediaType))throw Error('Asset catalog changed.');
   const bytes=await readOwnedWorkFile(data,[...base,'originals',`${asset.hash}.${ext}`],maxBytes);
   if(bytes.length!==asset.bytes||createHash('sha256').update(bytes).digest('hex')!==asset.hash)throw Error('Saved image changed.');
   const size=inspectWorkRaster(bytes,ext);if(size.mediaType!==asset.mediaType||size.width*size.height>16_000_000)throw Error('Image is unsupported or too large.');
   if(ext==='webp'){
    const still=inspectStaticWebp(bytes);
    if(still.width!==asset.width||still.height!==asset.height||still.width!==size.width||still.height!==size.height)throw Error('Saved WebP dimensions changed.');
   }
   await verify();return {mediaType:asset.mediaType,sha256:asset.hash,bytes:bytes.length,width:size.encodedWidth??size.width,height:size.encodedHeight??size.height,data:bytes.toString('base64')};
  }
  async function verifiedTimelineMedia(itemId,asset,verify){
   const exts={'video/mp4':'mp4','video/webm':'webm','audio/wav':'wav','audio/ogg':'ogg','audio/mpeg':'mp3'},ext=exts[asset.mediaType];
   if(!ext||!/^[a-zA-Z0-9_-]{1,128}$/.test(itemId)||!/^[a-f0-9]{64}$/.test(asset.hash)||!Number.isSafeInteger(asset.bytes)||asset.bytes<12||asset.bytes>512*1024||asset.storageRef!==`originals/${asset.hash}.${ext}`)throw Error('Unsupported saved media.');
   const base=['studio','assets',itemId,'assets'],catalog=JSON.parse((await readOwnedWorkFile(data,[...base,'catalog.json'],8*1024*1024)).toString('utf8'));
   const rows=[...(Array.isArray(catalog?.assets)?catalog.assets:[]),...(Array.isArray(catalog?.history)?catalog.history:[])];
   if(catalog.version!==1||rows.length>8192||!rows.some(row=>row.id===asset.id&&row.hash===asset.hash&&row.storageRef===asset.storageRef&&row.bytes===asset.bytes&&row.mediaType===asset.mediaType))throw Error('Asset catalog changed.');
   const bytes=await readOwnedWorkFile(data,[...base,'originals',`${asset.hash}.${ext}`],512*1024);
   const valid=ext==='mp4'?bytes.toString('ascii',4,8)==='ftyp':ext==='webm'?bytes.subarray(0,4).equals(Buffer.from([0x1a,0x45,0xdf,0xa3])):ext==='wav'?bytes.toString('ascii',0,4)==='RIFF'&&bytes.toString('ascii',8,12)==='WAVE':ext==='ogg'?bytes.toString('ascii',0,4)==='OggS':bytes.toString('ascii',0,3)==='ID3'||bytes[0]===0xff&&(bytes[1]&0xe0)===0xe0;
   if(!valid||bytes.length!==asset.bytes||createHash('sha256').update(bytes).digest('hex')!==asset.hash)throw Error('Saved media changed.');
   await verify();return {mediaType:asset.mediaType,sha256:asset.hash,bytes:bytes.length,data:bytes.toString('base64')};
  }
  async function assetPreview(params){
   if(closing||closed||!params||Object.keys(params).sort().join(',')!=='documentRevision,itemId,libraryRevision,operation,previewId'||params.operation!=='asset-preview'||typeof params.previewId!=='string')throw Error('Invalid asset preview.');
   const entry=assetPreviews.get(params.previewId);if(!entry||entry.itemId!==params.itemId||entry.libraryRevision!==params.libraryRevision||entry.documentRevision!==params.documentRevision||entry.serial!==selection)throw Error('Asset selection changed.');
   const {itemId,libraryRevision,documentRevision,serial,asset}=entry,item=issued.get(itemId);
   const verify=async()=>{await binding.assertCurrent();const actual=work.getState().items.find(row=>row.id===itemId);if(closing||closed||serial!==selection||issuedRevision!==libraryRevision||issued.get(itemId)!==item||!item||adapter.currentRevision()!==libraryRevision||actual?.id!==itemId||actual.kind!==item.kind||actual.documentVersion!==2||actual.documentRevision!==documentRevision)throw Error('Saved asset owner changed.');};
   await verify();const document=await assetDocument(itemId,documentRevision,item.kind,verify),current=document.assets.find(a=>a.id===asset.id&&a.hash===asset.hash);
   if(!current||!isDeepStrictEqual(current,asset))throw Error('Saved asset changed.');
   const raster=await verifiedRaster(itemId,asset,verify);
   await verify();const latest=await assetDocument(itemId,documentRevision,item.kind,verify);if(!latest.assets.some(a=>isDeepStrictEqual(a,asset)))throw Error('Saved asset changed.');await verify();return {itemId,libraryRevision,documentRevision,previewId:params.previewId,...raster};
  }
  function clearExport(){if(exportSession){exportSession.bytes.fill(0);exportSession=null;}}
  async function exportCurrent(scope){
   const check=()=>{const item=issued.get(scope.itemId),state=work.getState(),actual=state.items.find(row=>row.id===scope.itemId);
    if(closing||closed||renaming||selection!==scope.serial||!selected||selected.itemId!==scope.itemId||selected.serial!==scope.serial||selected.libraryRevision!==scope.libraryRevision||selected.documentRevision!==scope.documentRevision||selected.manifestHash!==scope.manifestHash||issuedRevision!==scope.libraryRevision||adapter.currentRevision()!==scope.libraryRevision||!item||item!==scope.item||item.documentVersion!==2||item.documentRevision!==scope.documentRevision||actual?.id!==item.id||actual.kind!==item.kind||actual.documentRevision!==item.documentRevision||editorView?.presentation==='editable'&&!editorView.flushConfirmed)throw Error('Saved export owner changed.');
   };
   await binding.assertCurrent();check();const bytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES);if(createHash('sha256').update(bytes).digest('hex')!==scope.manifestHash)throw Error('Saved export library changed.');
   const key=createHash('sha256').update(scope.itemId).digest('hex'),pointer=JSON.parse((await readOwnedWorkFile(data,['documents',key,'revisions.json'],2*1024*1024)).toString('utf8'));if(pointer?.version!==1||pointer.itemId!==scope.itemId||pointer.head!==scope.documentRevision||!Array.isArray(pointer.history)||pointer.history.at(-1)?.revision!==scope.documentRevision)throw Error('Saved export revision changed.');
   await binding.assertCurrent();check();
  }
  // Internal authority for a single selected saved document, video or motion revision. The render
  // process never chooses a source path; each original is revalidated against
  // its document, catalog, held identity, full digest and selected owner.
  async function renderAuthority({itemId,libraryRevision,documentRevision,format='mp4'}){
   if(!selected||selected.itemId!==itemId||selected.libraryRevision!==libraryRevision||selected.documentRevision!==documentRevision||selected.serial!==selection)throw Error('Saved render unavailable.');
   const item=issued.get(itemId);if(!item||!supportsSavedRender(item.kind,format)||item.documentVersion!==2||!Number.isSafeInteger(documentRevision))throw Error('Saved render unavailable.');
   const scope={itemId,libraryRevision,documentRevision,serial:selection,manifestHash:selected.manifestHash,item};await exportCurrent(scope);
   const verify=()=>exportCurrent(scope);
   return Object.freeze({assertCurrent:verify,async readSaved(id,revision){if(id!==itemId||revision!==documentRevision)throw Error('Saved render owner changed.');await verify();const saved=await work.readWorkDocument(id,{revision});await verify();return saved;},
    async resolveAsset({itemId:id,revision,asset}){
     if(id!==itemId||revision!==documentRevision||!asset||!/^[a-zA-Z0-9_-]{1,128}$/.test(itemId)||!/^[a-f0-9]{64}$/.test(asset.hash)||!Number.isSafeInteger(asset.bytes)||asset.bytes<1||asset.bytes>32*1024*1024)throw Error('Render asset unavailable.');
     const allowed={'image/png':['png'],'image/jpeg':['jpg','jpeg'],'image/webp':['webp'],'video/mp4':['mp4'],'video/webm':['webm'],'audio/wav':['wav'],'audio/ogg':['ogg'],'audio/mpeg':['mp3']},extensions=allowed[asset.mediaType],ext=extensions?.find(e=>asset.storageRef===`originals/${asset.hash}.${e}`);if(!ext)throw Error('Render asset unsupported.');
     await verify();const saved=await work.readWorkDocument(itemId,{revision});if(saved.recovered||saved.document.kind!==item.kind||!saved.document.assets.some(a=>isDeepStrictEqual(a,asset))||!referencesRenderAsset(saved.document,asset))throw Error('Render asset is not referenced.');
     const parts=['studio','assets',itemId,'assets'],catalog=JSON.parse((await readOwnedWorkFile(data,[...parts,'catalog.json'],8*1024*1024)).toString('utf8')),rows=[...(Array.isArray(catalog?.assets)?catalog.assets:[]),...(Array.isArray(catalog?.history)?catalog.history:[])];
     if(catalog.version!==1||rows.length>8192||!rows.some(row=>row.id===asset.id&&row.hash===asset.hash&&row.storageRef===asset.storageRef&&row.bytes===asset.bytes&&row.mediaType===asset.mediaType))throw Error('Render asset catalog changed.');
     let parent=data;for(const part of [...parts,'originals']){parent=path.join(parent,part);const st=await lstat(parent);if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(parent),parent))throw Error('Render asset owner changed.');}
     const file=path.join(parent,`${asset.hash}.${ext}`),named=await lstat(file,{bigint:true});if(!named.isFile()||named.isSymbolicLink()||named.nlink!==1n||named.size!==BigInt(asset.bytes)||!same(await realpath(file),file))throw Error('Render asset unavailable.');
     const handle=await openFile(file,'r');try{const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||before.ino!==named.ino||named.dev!==0n&&before.dev!==named.dev||before.size!==named.size)throw Error('Render asset changed.');const digest=createHash('sha256'),buffer=Buffer.alloc(32768);let offset=0;while(offset<asset.bytes){const n=(await handle.read(buffer,0,Math.min(buffer.length,asset.bytes-offset),offset)).bytesRead;if(!n)throw Error('Render asset incomplete.');digest.update(buffer.subarray(0,n));offset+=n;}buffer.fill(0);const after=await handle.stat({bigint:true}),entry=await lstat(file,{bigint:true});if(digest.digest('hex')!==asset.hash||after.ino!==before.ino||after.size!==before.size||after.mtimeNs!==before.mtimeNs||after.ctimeNs!==before.ctimeNs||entry.isSymbolicLink()||entry.nlink!==1n||entry.ino!==before.ino||entry.dev!==0n&&entry.dev!==before.dev||!same(await realpath(file),file))throw Error('Render asset changed.');await verify();return {record:structuredClone(asset),filePath:file};}finally{await handle.close();}
    }});
  }
  async function exportOpen(params){
   if(!params||Object.keys(params).sort().join(',')!=='documentRevision,format,itemId,libraryRevision')throw Error('Invalid saved export request.');const {itemId,libraryRevision,documentRevision,format}=params;
   if(exportSession&&Date.now()>=exportSession.expires)clearExport();
   if(exportSession||exporting||closing||closed||!selected||selected.itemId!==itemId||selected.libraryRevision!==libraryRevision||selected.documentRevision!==documentRevision||selected.serial!==selection)throw Error('Saved export unavailable.');
   const item=issued.get(itemId);if(!item||!((item.kind==='document'&&format==='docx')||(item.kind==='slides'&&format==='pptx')||(['image','design'].includes(item.kind)&&['png','jpeg','webp'].includes(format))||(item.kind==='video'&&['srt','vtt'].includes(format))))throw Error('Unsupported saved export.');
   clearExport();exporting=true;const scope={itemId,libraryRevision,documentRevision,serial:selection,manifestHash:selected.manifestHash,item};
   try{
    await exportCurrent(scope);const saved=await work.readWorkDocument(itemId,{revision:documentRevision});if(saved.recovered||saved.revision!==documentRevision||saved.document?.id!==itemId||saved.document?.kind!==item.kind)throw Error('Saved export document changed.');await exportCurrent(scope);
    const images=new Map();let imageBytes=0;const resolveAsset=async id=>{await exportCurrent(scope);if(images.has(id))return images.get(id);const asset=saved.document.assets.find(value=>value.id===id);if(!asset)throw Error('Export image unavailable.');const raster=await verifiedRaster(itemId,asset,()=>exportCurrent(scope),8*1024*1024);imageBytes+=raster.bytes;if(imageBytes>32*1024*1024)throw Error('Export image budget exceeded.');const result={bytes:Buffer.from(raster.data,'base64'),mediaType:raster.mediaType};images.set(id,result);return result;};
    const subtitles=format==='srt'||format==='vtt';
    let built;
    if(subtitles){
     const {timebase,captions}=saved.document.data;
     // The native writer receives only the saved timing and display text. Match UTF-8
     // file output for unpaired UTF-16 surrogates before serializing the source.
     const cues=captions.map(({start,end,text})=>({start,end,text:text.toWellFormed()}));
     built={bytes:Buffer.from(JSON.stringify({timebase,cues}),'utf8'),payload:'subtitle-cues-v1',warnings:[]};
    }else if(format==='docx'){
     built=await (await import('../../electron/work-docx-export.mjs')).buildDocx({document:saved.document,resolveAsset});
    }else if(format==='pptx'){
     built=await (await import('../../electron/work-pptx-export.mjs')).buildWorkPptx({document:saved.document,resolveAsset});
    }else{
     built=await (await import('./ordinary-work-png.mjs')).prepareOrdinaryRaster({document:saved.document,resolveAsset,format});
    }
    if(!Buffer.isBuffer(built.bytes)||built.bytes.length<1||built.bytes.length>32*1024*1024||!Array.isArray(built.warnings)||built.warnings.length>32||built.warnings.some(w=>typeof w!=='string'||w.length>500))throw Error('Saved export exceeds capacity.');
    if(format==='docx'){const {readOfficeArchive}=await import('../work/ooxml-import.mjs');await readOfficeArchive(built.bytes,'docx');}await exportCurrent(scope);const latest=await work.readWorkDocument(itemId,{revision:documentRevision});if(latest.recovered||!isDeepStrictEqual(latest.document,saved.document))throw Error('Saved export changed.');await exportCurrent(scope);
    const transferId=randomUUID(),digest=createHash('sha256').update(built.bytes).digest('hex');exportSession={scope,transferId,bytes:built.bytes,offset:0,expires:Date.now()+120000};return {transferId,itemId,libraryRevision,documentRevision,format,totalBytes:built.bytes.length,sha256:digest,warnings:built.warnings,...(built.payload?{payload:built.payload}:{})};
   }finally{exporting=false;}
  }
  async function exportChunk(params){
   if(!params||Object.keys(params).sort().join(',')!=='offset,transferId')throw Error('Invalid saved export chunk.');const {transferId,offset}=params;
   const e=exportSession;if(!e||e.transferId!==transferId||e.busy||Date.now()>=e.expires||!Number.isSafeInteger(offset)||offset!==e.offset||offset>=e.bytes.length)throw Error('Saved export transfer changed.');
   e.busy=true;try{await exportCurrent(e.scope);if(exportSession!==e)throw Error('Saved export transfer changed.');const end=Math.min(offset+32768,e.bytes.length),data=e.bytes.subarray(offset,end).toString('base64');await exportCurrent(e.scope);if(exportSession!==e)throw Error('Saved export transfer changed.');e.offset=end;return {transferId,offset,data,nextOffset:end===e.bytes.length?null:end};}catch(error){if(exportSession===e)clearExport();throw error;}finally{e.busy=false;}
  }
  async function exportClose(params){if(!params||Object.keys(params).sort().join(',')!=='transferId')throw Error('Invalid saved export close.');const {transferId}=params,e=exportSession;if(!e||e.transferId!==transferId)throw Error('Saved export transfer unavailable.');let complete=false;try{if(!e.busy&&e.offset===e.bytes.length&&Date.now()<e.expires){await exportCurrent(e.scope);complete=exportSession===e;}}catch{}finally{if(exportSession===e)clearExport();}return {released:true,complete};}
  async function editorCurrent(view){
   await binding.assertCurrent();const item=issued.get(view.itemId),state=work.getState(),actual=state.items.find(row=>row.id===view.itemId);
   if(closing||closed||renaming||editorView!==view||selection!==view.serial||issuedRevision!==view.libraryRevision||adapter.currentRevision()!==view.libraryRevision||!item||item.kind!==view.kind||!['document','slides','design','image','motion','video'].includes(item.kind)||item.documentVersion!==2||item.documentRevision!==view.documentRevision||actual?.id!==item.id||actual.kind!==item.kind||actual.documentVersion!==item.documentVersion||actual.documentRevision!==item.documentRevision)throw Error('Selected editor owner changed.');
   const bytes=await readOwnedWorkFile(data,['manifest.json'],WORK_MANIFEST_MAX_BYTES),manifest=JSON.parse(bytes.toString('utf8'));
   if(manifest?.version!==1||!Array.isArray(manifest.items)||manifest.items.length!==state.items.length||manifest.items.length>MAX_WORK_ITEMS)throw Error('Selected editor library changed.');
   const live=new Map(state.items.map(row=>[row.id,JSON.stringify(row)]));if(live.size!==state.items.length||manifest.items.some(row=>{if(!row?.item||live.get(row.item.id)!==JSON.stringify(row.item))return true;live.delete(row.item.id);return false;})||live.size)throw Error('Selected editor library changed.');
   const key=createHash('sha256').update(view.itemId).digest('hex'),pointer=JSON.parse((await readOwnedWorkFile(data,['documents',key,'revisions.json'],2*1024*1024)).toString('utf8'));
   if(pointer?.version!==1||pointer.itemId!==view.itemId||pointer.head!==view.documentRevision||!Array.isArray(pointer.history)||pointer.history.at(-1)?.revision!==view.documentRevision)throw Error('Selected editor revision changed.');
   await binding.assertCurrent();if(editorView!==view||selection!==view.serial)throw Error('Selected editor owner changed.');
  }
  async function editorOpen({itemId,libraryRevision,documentRevision,viewId,navigationEpoch,presentation='read-only'}){
   if(!['read-only','editable'].includes(presentation)||presentation==='editable'&&(typeof binding.assertWorkMutation!=='function'||typeof binding.publishWorkFile!=='function'||renameUnknown)||closing||closed||renaming||!selected||selected.itemId!==itemId||selected.libraryRevision!==libraryRevision||selected.documentRevision!==documentRevision||selected.serial!==selection||typeof viewId!=='string'||!Number.isSafeInteger(navigationEpoch)||navigationEpoch<1)throw Error('Selected editor unavailable.');
   const item=issued.get(itemId);if(!item||!['document','slides','design','image','motion','video'].includes(item.kind)||presentation==='read-only'&&item.kind!=='document'||item.documentVersion!==2||item.documentRevision!==documentRevision)throw Error('Selected editor unavailable.');
   await revokeEditor();clearExport();const view={itemId,libraryRevision,documentRevision,viewId,navigationEpoch,kind:item.kind,serial:selection,presentation,flushes:new Map(),flushConfirmed:false};editorView=view;
   try{await editorCurrent(view);const saved=await work.readWorkDocument(itemId,{revision:documentRevision});if(saved.recovered||saved.document?.id!==itemId||saved.document?.kind!==view.kind||saved.revision!==documentRevision)throw Error('Selected editor document unavailable.');await editorCurrent(view);
    const readMethods=['work.document.read','work.document.readChunk'];
    const methods=presentation==='editable'?[...readMethods,'work.document.commit','work.document.transfer.begin','work.document.transfer.chunk','work.document.transfer.commit','work.document.transfer.cancel','editor.dirty.changed','editor.selection.changed','editor.flush.completed',...EDITOR_DRAFT_METHODS]:readMethods;
    const grant=editor.registerView({viewId,navigationEpoch,itemId,kind:view.kind,methods,commands:[]});await editorCurrent(view);return {binding:{...grant,kind:view.kind,...(presentation==='read-only'?{presentation}: {})}};
   }catch(error){if(editorView===view)await revokeEditor({force:true});throw error;}
  }
  async function editorRequest({viewId,navigationEpoch,request}){
   const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch)throw Error('Selected editor unavailable.');
   const parsed=parseEditorRequest(JSON.stringify(request)),read=['work.document.read','work.document.readChunk'].includes(parsed.method),writing=['work.document.commit','work.document.transfer.commit'].includes(parsed.method);
   if(view.presentation==='read-only'&&!read||parsed.method==='work.document.read'&&(Object.keys(parsed.params).length!==1||parsed.params.itemId!==view.itemId))throw Object.assign(Error('Editor method unavailable.'),{code:'rejected'});
   let context;try{
    await editorCurrent(view);if(writing){if(editorCommitContext||renaming||renameUnknown)throw Object.assign(Error('Editor write unavailable.'),{code:'rejected'});context={view,publication:null};editorCommitContext=context;}
    const effective=parsed.method==='work.document.read'?{...parsed,params:{...parsed.params,revision:view.documentRevision}}:parsed;
    const source={generation:binding.generation,viewId,navigationEpoch,url:EDITOR_DOCUMENT_URL,topFrame:true};
    const reply=await editor.request(source,JSON.stringify(effective));
    let publication;if(context?.publication){
     const p=context.publication,libraryRevision=adapter.currentRevision();
     if(editorView!==view||selection!==view.serial||libraryRevision===p.previousLibraryRevision)throw Object.assign(Error('Editor library revision unavailable.'),{code:'unknown'});
     issuedRevision=libraryRevision;issued.set(view.itemId,p.item);view.libraryRevision=libraryRevision;view.documentRevision=p.documentRevision;selected={...selected,libraryRevision,documentRevision:p.documentRevision,manifestHash:p.manifestHash};
     publication={itemId:p.itemId,previousLibraryRevision:p.previousLibraryRevision,libraryRevision,previousRevision:p.previousRevision,documentRevision:p.documentRevision};
    }
    if(view.presentation==='editable'&&!read)view.flushConfirmed=false;
    await editorCurrent(view);return {reply,...(publication?{publication}:{})};
   }catch(error){if(context?.publication||error?.code==='unknown'){renameUnknown=true;error=Object.assign(Error('Editor save outcome unknown.'),{code:'unknown'});}else if(writing){error=Object.assign(Error('Editor save was not admitted.'),{code:'rejected'});}if(editorView===view)await revokeEditor({force:true});throw error;}
   finally{if(editorCommitContext===context)editorCommitContext=null;}
  }
  function editorSource(view){return {generation:binding.generation,viewId:view.viewId,navigationEpoch:view.navigationEpoch,url:EDITOR_DOCUMENT_URL,topFrame:true};}
  async function editorLifecycle({viewId,navigationEpoch}){const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.presentation!=='editable')throw Error('Editor unavailable.');await editorCurrent(view);return editor.lifecycleState(editorSource(view));}
  async function editorFlushBegin({viewId,navigationEpoch,timeoutMs}){const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.presentation!=='editable'||view.flushes.size>=8)throw Error('Editor unavailable.');await editorCurrent(view);const ticket=editor.requestFlush(editorSource(view),{timeoutMs});ticket.completion.catch(()=>{});view.flushes.set(ticket.flushId,ticket.completion);return {flushId:ticket.flushId};}
  async function editorFlushAwait({viewId,navigationEpoch,flushId}){const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.presentation!=='editable')throw Error('Editor unavailable.');const completion=view.flushes.get(flushId);if(!completion)throw Error('Editor flush unavailable.');const receipt=await completion;await editorCurrent(view);const state=editor.lifecycleState(editorSource(view));if(state.dirty||state.outcomeUnknown||state.pendingMutations||state.pendingTransfers||state.pendingDrafts||state.editSequence!==receipt.editSequence||state.savedSequence!==receipt.editSequence||state.savedRevision!==receipt.revision)throw Error('Editor changed after flush.');view.flushes.delete(flushId);view.flushConfirmed=true;return receipt;}
  // Private source lease; a caller never supplies a path. Opening verifies the
  // selected saved timeline, its catalog and every original byte with bounded
  // reads. The held file and named entry are checked around every range.
  async function closeMedia(){const lease=mediaLease;mediaLease=null;if(lease)await lease.handle.close();}
  async function editorMediaOpen({viewId,navigationEpoch,documentRevision,assetId}){
   const view=editorView;if(!view||view.kind!=='video'||!/^[a-zA-Z0-9_-]{1,128}$/.test(view.itemId)||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.documentRevision!==documentRevision||mediaLease||typeof assetId!=='string'||!assetId||assetId.length>128)throw Error('Selected timeline media unavailable.');
   const verify=async()=>{if(view.documentRevision!==documentRevision)throw Error('Timeline media revision changed.');await editorCurrent(view);if(view.documentRevision!==documentRevision)throw Error('Timeline media revision changed.');};await verify();const document=await assetDocument(view.itemId,documentRevision,'video',verify);
   const asset=document.assets.find(value=>value.id===assetId),clips=document.data.tracks.flatMap(track=>track.clips);
   const exts={'video/mp4':'mp4','video/webm':'webm','audio/wav':'wav','audio/ogg':'ogg','audio/mpeg':'mp3'},ext=asset&&exts[asset.mediaType];
   if(!asset||!ext||!clips.some(clip=>clip.assetId===assetId&&['video','audio'].includes(clip.kind)&&asset.mediaType.startsWith(clip.kind+'/'))||!Number.isSafeInteger(asset.bytes)||asset.bytes<=512*1024||asset.bytes>32*1024*1024||!/^[a-f0-9]{64}$/.test(asset.hash)||asset.storageRef!==`originals/${asset.hash}.${ext}`)throw Error('Timeline media unsupported.');
   const parts=['studio','assets',view.itemId,'assets'],catalog=JSON.parse((await readOwnedWorkFile(data,[...parts,'catalog.json'],8*1024*1024)).toString('utf8'));
   const rows=[...(Array.isArray(catalog?.assets)?catalog.assets:[]),...(Array.isArray(catalog?.history)?catalog.history:[])];
   if(catalog.version!==1||rows.length>8192||!rows.some(row=>row.id===asset.id&&row.hash===asset.hash&&row.storageRef===asset.storageRef&&row.bytes===asset.bytes&&row.mediaType===asset.mediaType))throw Error('Timeline media catalog changed.');
   let parent=data;for(const part of [...parts,'originals']){parent=path.join(parent,part);const st=await lstat(parent);if(!st.isDirectory()||st.isSymbolicLink()||!same(await realpath(parent),parent))throw Error('Timeline media owner changed.');}
   const file=path.join(parent,`${asset.hash}.${ext}`),entry=await lstat(file,{bigint:true});if(!entry.isFile()||entry.isSymbolicLink()||entry.nlink!==1n||entry.size!==BigInt(asset.bytes)||!same(await realpath(file),file))throw Error('Timeline media unavailable.');
   const handle=await openFile(file,'r');let admitted=false;try{
    const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||before.ino!==entry.ino||entry.dev!==0n&&before.dev!==entry.dev||before.size!==entry.size)throw Error('Timeline media changed.');
    const verifyFile=async()=>{const held=await handle.stat({bigint:true}),named=await lstat(file,{bigint:true});if(held.ino!==before.ino||held.size!==before.size||held.mtimeNs!==before.mtimeNs||held.ctimeNs!==before.ctimeNs||named.isSymbolicLink()||named.nlink!==1n||named.ino!==before.ino||named.dev!==0n&&named.dev!==before.dev||!same(await realpath(file),file))throw Error('Timeline media changed.');await verify();};
    const hash=createHash('sha256'),buffer=Buffer.alloc(32768);let offset=0,header=Buffer.alloc(0);while(offset<asset.bytes){const n=(await handle.read(buffer,0,Math.min(buffer.length,asset.bytes-offset),offset)).bytesRead;if(!n)throw Error('Timeline media incomplete.');if(!offset)header=Buffer.from(buffer.subarray(0,12));hash.update(buffer.subarray(0,n));offset+=n;}buffer.fill(0);
    const valid=ext==='mp4'?header.toString('ascii',4,8)==='ftyp':ext==='webm'?header.subarray(0,4).equals(Buffer.from([0x1a,0x45,0xdf,0xa3])):ext==='wav'?header.toString('ascii',0,4)==='RIFF'&&header.toString('ascii',8,12)==='WAVE':ext==='ogg'?header.toString('ascii',0,4)==='OggS':header.toString('ascii',0,3)==='ID3'||header[0]===0xff&&(header[1]&0xe0)===0xe0;
    if(!valid||hash.digest('hex')!==asset.hash)throw Error('Timeline media digest changed.');await verifyFile();if(mediaLease||editorView!==view)throw Error('Timeline media owner changed.');
    const transferId=randomUUID();mediaLease={handle,verifyFile,view,transferId,size:asset.bytes,served:0,busy:false};admitted=true;return {transferId,assetId,mediaType:asset.mediaType,sha256:asset.hash,bytes:asset.bytes};
   }finally{if(!admitted)await handle.close();}
  }
  async function editorMediaRead({viewId,navigationEpoch,transferId,offset,length}){
   const lease=mediaLease;if(!lease||lease.transferId!==transferId||lease.view.viewId!==viewId||lease.view.navigationEpoch!==navigationEpoch||lease.busy||!Number.isSafeInteger(offset)||offset<0||!Number.isSafeInteger(length)||length<1||length>32768||offset+length>lease.size||lease.served+length>128*1024*1024)throw Error('Timeline media range unavailable.');
   lease.busy=true;try{await lease.verifyFile();const buffer=Buffer.alloc(length),n=(await lease.handle.read(buffer,0,length,offset)).bytesRead;if(n!==length)throw Error('Timeline media range incomplete.');await lease.verifyFile();if(mediaLease!==lease)throw Error('Timeline media revoked.');lease.served+=n;return {transferId,offset,data:buffer.toString('base64')};}catch(error){if(mediaLease===lease)await closeMedia();throw error;}finally{lease.busy=false;}
  }
  async function editorMediaClose({viewId,navigationEpoch,transferId}){const lease=mediaLease;if(!lease||lease.transferId!==transferId||lease.view.viewId!==viewId||lease.view.navigationEpoch!==navigationEpoch||lease.busy)throw Error('Timeline media close unavailable.');await closeMedia();return {released:true};}
  async function editorAssets({viewId,navigationEpoch,documentRevision}){
   const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.documentRevision!==documentRevision)throw Error('Selected editor unavailable.');
   const verify=()=>editorCurrent(view);try{await verify();
   const document=await assetDocument(view.itemId,view.documentRevision,view.kind,verify);
   const nodes=view.kind==='video'?document.data.tracks.flatMap(track=>track.clips):view.kind==='document'?document.data.blocks:view.kind==='slides'?document.data.slides.flatMap(slide=>slide.nodes):view.kind==='motion'?document.data.scenes.flatMap(scene=>scene.nodes):document.data.artboards.flatMap(artboard=>artboard.nodes);
   const referenced=new Set(nodes.filter(node=>view.kind==='video'?['image','video','audio'].includes(node.kind):node.type==='image').map(node=>node.assetId));
   const selected=document.assets.filter(asset=>referenced.has(asset.id)&&(view.kind!=='video'||nodes.some(clip=>clip.assetId===asset.id&&asset.mediaType.startsWith(clip.kind+'/')))&&(view.kind==='video'?['image/png','image/jpeg','image/webp','video/mp4','video/webm','audio/wav','audio/ogg','audio/mpeg']:['image/png','image/jpeg','image/webp']).includes(asset.mediaType)&&Number.isSafeInteger(asset.bytes)&&asset.bytes>=12&&asset.bytes<=512*1024);
   let total=0;const images=[];for(const asset of selected){
    if(images.length>=16||total+asset.bytes>512*1024)continue;
    let raster;try{raster=await (asset.mediaType.startsWith('image/')?verifiedRaster(view.itemId,asset,verify):verifiedTimelineMedia(view.itemId,asset,verify));}catch{await verify();continue;}
    total+=raster.bytes;images.push({assetId:asset.id,mediaType:raster.mediaType,sha256:raster.sha256,bytes:raster.bytes,data:raster.data});
   }
   await verify();const latest=await assetDocument(view.itemId,view.documentRevision,view.kind,verify);
   if(!isDeepStrictEqual(latest,document))throw Error('Saved editor document changed.');await verify();
   const largeMedia=view.kind==='video'?document.assets.filter(asset=>referenced.has(asset.id)&&nodes.some(clip=>clip.assetId===asset.id&&['audio','video'].includes(clip.kind)&&asset.mediaType.startsWith(clip.kind+'/'))&&['video/mp4','video/webm','audio/wav','audio/ogg','audio/mpeg'].includes(asset.mediaType)&&Number.isSafeInteger(asset.bytes)&&asset.bytes>512*1024&&asset.bytes<=8*1024*1024).slice(0,1).map(asset=>({assetId:asset.id,mediaType:asset.mediaType,sha256:asset.hash,bytes:asset.bytes})):[];
   return {generation:binding.generation,viewId,navigationEpoch,itemId:view.itemId,documentRevision,images,...(view.kind==='video'?{largeMedia}:{})};
   }catch(error){if(editorView===view)await revokeEditor({force:true});throw error;}
  }
  async function editorClose({viewId,navigationEpoch}){const view=editorView;if(!view||view.viewId!==viewId||view.navigationEpoch!==navigationEpoch||view.presentation==='editable'&&!view.flushConfirmed)throw Error('Selected editor unavailable.');await revokeEditor();return {revoked:true};}
  async function assets(params){
   if(closing||closed||!params||params.operation!=='assets'||Object.keys(params).some(k=>!['operation','itemId','libraryRevision','documentRevision','query','cursor'].includes(k))||typeof params.itemId!=='string'||typeof params.libraryRevision!=='string'||!Number.isSafeInteger(params.documentRevision)||params.documentRevision<0||typeof (params.query??'')!=='string'||(params.query??'').length>200||params.cursor!==undefined&&typeof params.cursor!=='string')throw Error('Invalid saved asset request.');
   const {itemId,libraryRevision,documentRevision}=params,query=params.query??'',scope=JSON.stringify([itemId,libraryRevision,documentRevision,query]);let offset=0;
   if(params.cursor){const c=assetCursors.get(params.cursor);if(!c||c.scope!==scope||c.serial!==selection)throw Error('Saved asset page changed.');offset=c.offset;assetCursors.delete(params.cursor);}
   else {await revokeEditor();clearExport();selection++;assetCursors.clear();assetPreviews.clear();}
   const serial=selection,item=issued.get(itemId);
   if(!item||issuedRevision!==libraryRevision||item.documentVersion!==2||item.documentRevision!==documentRevision)throw Error('Work selection changed.');
   const verify=async()=>{await binding.assertCurrent();const actual=work.getState().items.find(row=>row.id===itemId);if(closing||closed||serial!==selection||issuedRevision!==libraryRevision||issued.get(itemId)!==item||adapter.currentRevision()!==libraryRevision||actual?.id!==itemId||actual.kind!==item.kind||actual.documentVersion!==2||actual.documentRevision!==documentRevision)throw Error('Saved asset owner changed.');};
   await verify();const document=await assetDocument(itemId,documentRevision,item.kind,verify);
   const cleanName=value=>String(value).split(/[\\/]/).at(-1).replace(/[\x00-\x1f\x7f]/g,' ').trim()||'Unnamed asset';
   const rows=document.assets.filter(asset=>cleanName(asset.name).toLocaleLowerCase().includes(query.toLocaleLowerCase()));
   await verify();const items=rows.slice(offset,offset+25).map(asset=>{const row={name:cleanName(asset.name),mediaType:asset.mediaType,bytes:asset.bytes,provenance:typeof asset.origin==='string'?asset.origin:asset.origin?.type};if(['image/png','image/jpeg','image/webp'].includes(asset.mediaType)&&asset.bytes>=12&&asset.bytes<=512*1024){const previewId=randomUUID();assetPreviews.set(previewId,{itemId,libraryRevision,documentRevision,serial,asset:structuredClone(asset)});row.previewId=previewId;}return row;});let nextCursor=null;if(offset+items.length<rows.length){nextCursor=randomUUID();assetCursors.set(nextCursor,{scope,serial,offset:offset+items.length});}
   return{itemId,libraryRevision,documentRevision,query,items,nextCursor};
  }
  async function templates(params){
   if(closing||closed||!params||typeof params!=='object')throw Error('Template read unavailable.');
   const detail=params.id!==undefined;
   if(detail){if(Object.keys(params).sort().join(',')!=='id,operation,revision'||typeof params.id!=='string'||typeof params.revision!=='string'||params.revision!==templateRevision||!templateIssued.has(params.id))throw Error('Template selection changed.');}
   else if(Object.keys(params).some(k=>!['operation','query','favorites','cursor','revision'].includes(k))||typeof (params.query??'')!=='string'||(params.query??'').length>500||typeof (params.favorites??false)!=='boolean'||params.cursor!==undefined&&typeof params.cursor!=='string')throw Error('Invalid template query.');
   let serial,offset=0,scope;
   if(detail){serial=templateSerial;scope=templateScope;}
   else {scope=JSON.stringify([params.query??'',params.favorites??false]);if(!params.cursor){templateSerial++;templateIssued.clear();templateCursors.clear();templateRevision=null;templateScope=scope;}else{const cursor=templateCursors.get(params.cursor);if(!cursor||cursor.scope!==scope||params.revision!==templateRevision)throw Error('Template query changed.');offset=cursor.offset;templateCursors.delete(params.cursor);}serial=templateSerial;}
   await binding.assertCurrent();const snapshot=await templateSnapshot(data,detail?params.id:undefined);await binding.assertCurrent();if(closing||closed||serial!==templateSerial||scope!==templateScope)throw Error('Template query changed.');
   if(detail||params.cursor){if(snapshot.revision!==templateRevision)throw Error('Template catalog changed.');}else templateRevision=snapshot.revision;
   if(detail){const row=snapshot.items.find(item=>item.id===params.id);if(!row||JSON.stringify(row)!==JSON.stringify(templateIssued.get(params.id)))throw Error('Template selection changed.');return {revision:snapshot.revision,items:[{...row,layout:snapshot.layout}],nextCursor:null};}
   const matches=filterCreativeTemplates({templates:snapshot.items,query:params.query??'',favorites:params.favorites??false}),items=matches.slice(offset,offset+25);for(const item of items)templateIssued.set(item.id,item);
   let nextCursor=null;if(offset+items.length<matches.length){nextCursor=randomUUID();templateCursors.set(nextCursor,{offset:offset+items.length,scope});}return {revision:snapshot.revision,items,nextCursor};
  }
  async function brandAuthority(){if(closing||closed)throw Error('Work owner unavailable.');await binding.assertCurrent();if(closing||closed)throw Error('Work owner unavailable.');return {current:true};}
  const brands=createOrdinaryBrandReader({data,assertCurrent:binding.assertCurrent,isClosing:()=>closing||closed});
  function close(){return closePromise??=(async()=>{if(editorView?.presentation==='editable'&&!editorView.flushConfirmed)throw Error('Editor close is not confirmed.');closing=true;const errors=[];if(officeTransfer){officeTransfer.bytes.fill(0);officeTransfer=null;}for(const review of officeReviews.values())for(const payload of review.assetPayloads??[])payload.bytes?.fill(0);officeReviews.clear();try{await closeMedia();}catch(error){errors.push(error);}for(const owner of [editor,adapter,work])try{await owner.close();}catch(error){errors.push(error);}closed=true;if(errors.length)throw new AggregateError(errors,'Work reader close unconfirmed.');return{confirmed:true};})();}
  const jobs=createOrdinarySavedJobsReader({data,profileRoot:binding.dataDir,readOwned:readOwnedWorkFile,assertCurrent:()=>binding.assertCurrent(),isClosing:()=>closing||closed});
  return Object.freeze({read,open,finishDocument,assets,assetPreview,templates,brands,brandAuthority,jobs,create,officeImport,rename,editParagraph,exportOpen,exportChunk,exportClose,renderAuthority,editorOpen,editorRequest,editorAssets,editorMediaOpen,editorMediaRead,editorMediaClose,editorLifecycle,editorFlushBegin,editorFlushAwait,editorClose,close});
 }catch(error){const cleanup=[];for(const owner of [editor,adapter,work])try{await owner?.close();}catch(failure){cleanup.push(failure);}if(cleanup.length)throw new AggregateError([error,...cleanup],'Work reader startup and cleanup failed.');throw error;}
}
