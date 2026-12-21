import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,readFile,realpath,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument,validateWorkDocument} from '../../src/shared/work-documents.mjs';
import {createWorkTemplateStore,CREATIVE_TEMPLATES,instantiateWorkTemplate} from '../../src/work/templates.mjs';
const [dir,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(dir),parts=path.relative(root,profile).split(path.sep);assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-templates');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});const unavailable=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable};
const svc=await createWorkService({dataDir,projectsDir,runtime});
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYI+oIAAJzAQMIe05zAAAAAElFTkSuQmCC','base64');
const assets=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>({width:1,height:1,thumbnail:buffer})});
const rootDir=path.join(dataDir,'studio','templates'),catalog=createWorkTemplateStore({rootDir,validateDocument:validateWorkDocument});
const file=path.join(rootDir,'templates.json'),hash=b=>createHash('sha256').update(b).digest('hex');
const canonical=doc=>{
  const data=structuredClone(doc.data),keys=new Map(doc.assets.map((a,i)=>[a.id,'media'+i]));
  const walk=(v,fn)=>{if(Array.isArray(v))v.forEach(x=>walk(x,fn));else if(v&&typeof v==='object'){fn(v);Object.values(v).forEach(x=>walk(x,fn));}};
  walk(data,v=>{if(v.id){assert(!keys.has(v.id));keys.set(v.id,'object'+keys.size);}});
  walk(data,v=>{for(const [k,x]of Object.entries(v))if((k==='id'||k.endsWith('Id'))&&keys.has(x))v[k]=keys.get(x);});
  return data;
};
try{
  if(mode==='seed'){
    const doc=createWorkDocument('design',{title:'Saved source Ω'});const media=await assets.importBytes({itemId:doc.id,name:'Real cover.png',mediaType:'image/png',buffer:png});
    doc.assets=[media];doc.data.artboards[0].nodes=[{id:'placed',type:'image',assetId:media.id,x:20,y:14,width:128,height:96,rotation:7,opacity:.75,locked:false,hidden:false}];
    const source=(await svc.createDocument({kind:'design',document:doc})).document;
    const template=await catalog.save({document:source,title:'Original user template',category:'reports'});await catalog.favorite('creative-video-starter',true);
    const saved=JSON.parse(await readFile(file));saved.retained={keep:'Existing future metadata'};await writeFile(file,JSON.stringify(saved));process.stdout.write(JSON.stringify({item:source.id,template:template.id}));
  }else if(mode==='verify'){
    const rows=svc.getState().items;assert.equal(rows.length,14);
    const saved=JSON.parse(await readFile(file));assert.deepEqual(saved.retained,{keep:'Existing future metadata'});
    const library=await catalog.list();assert.equal(library.length,13);assert.equal(library.filter(t=>t.favorite).length,2);assert(library.find(t=>t.id==='creative-report').favorite);
    const user=library.find(t=>!t.builtin);assert.equal(user.title,'Saved source Ω');assert.equal(user.category,'personal');assert.equal(user.document.kind,'design');
    const source=(await svc.readWorkDocument(user.document.id)).document;assert.deepEqual(source,user.document);
    for(const original of CREATIVE_TEMPLATES){
      const row=rows.find(i=>i.title===original.title);assert.ok(row,original.title);const doc=(await svc.readWorkDocument(row.id)).document;
      const expected=await instantiateWorkTemplate(original);assert.deepEqual(canonical(doc),canonical(expected));assert.equal(doc.kind,expected.kind);
      assert.equal(doc.revision,0);assert.equal((await svc.listWorkVersions(doc.id)).versions.length,1);
    }
    const duplicated=rows.find(i=>i.id!==source.id&&i.title===source.title);assert.ok(duplicated);const copy=(await svc.readWorkDocument(duplicated.id)).document;
    assert.deepEqual(canonical(copy),canonical(source));assert.equal(copy.assets.length,1);assert.notEqual(copy.assets[0].id,source.assets[0].id);assert.equal(copy.assets[0].origin,'converted');
    const blob=await assets.read({itemId:copy.id,assetId:copy.assets[0].id,hash:copy.assets[0].hash});assert.equal(hash(blob.buffer),hash(png));
    process.stdout.write(JSON.stringify({builtins:12,favorites:2,independentUserCopy:duplicated.id,source:source.id,managedPng:hash(png),retained:saved.retained.keep}));
  }else throw Error('Unknown mode');
}finally{await assets.close();await svc.close();}
