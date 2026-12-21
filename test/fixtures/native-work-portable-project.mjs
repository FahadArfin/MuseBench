import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {createRequire} from 'node:module';
import {mkdir, realpath, readFile, writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createWorkProjectPackage,validateWorkProjectPackage} from '../../src/work/project-packages.mjs';

const [directory,mode]=process.argv.slice(2),root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-portable-project');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const fail=()=>{throw Error('Offline fixture');},runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const svc=await createWorkService({dataDir,projectsDir,runtime});
const {PNG}=createRequire(import.meta.url)('pngjs');
const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{const p=PNG.sync.read(buffer);return{width:p.width,height:p.height,thumbnail:buffer};}});
const sha=b=>createHash('sha256').update(b).digest('hex');
try{
    if(mode==='seed'){
        const doc=createWorkDocument('document',{title:'Bilingual publication'});
        const records=[];
        for(const [i,name] of ['Cover.png','Revised cover.png','Unrelated.png'].entries()){
            const png=new PNG({width:16,height:8});for(let j=0;j<16*8;j++)png.data.set([i*94,135,185,255],j*4);
            records.push(await store.importBytes({itemId:doc.id,name,mediaType:'image/png',buffer:PNG.sync.write(png)}));
        }
        const item=await svc.createDocument({kind:'document',document:{...doc,assets:records,data:{...doc.data,blocks:[...doc.data.blocks,{id:randomUUID(),type:'image',assetId:records[0].id,width:160,height:80,alt:'غلاف'}]}}});
        const first=(await svc.readWorkDocument(item.itemId)).document;
        const edited={...first.data,blocks:first.data.blocks.map(b=>b.type==='image'?{...b,assetId:records[1].id}:b)};
        await svc.commitWorkEdit({itemId:item.itemId,expectedRevision:0,origin:'user',operations:[{type:'replaceData',data:edited},{type:'rename',title:'Publication à partager'}]});
        await writeFile(path.join(profile,'fixture-source.json'),JSON.stringify({id:item.itemId}),{flag:'wx'});
        process.stdout.write(JSON.stringify({id:item.itemId,assets:records.map(a=>a.hash)}));
    }else if(mode==='verify-import'){
        const {id}=JSON.parse(await readFile(path.join(profile,'fixture-source.json'),'utf8'));
        const rows=svc.getState().items;assert.equal(rows.length,3);
        const dup=rows.find(i=>i.title==='Publication à partager copy'), imported=rows.find(i=>i.id!==id&&i.id!==dup.id);
        const read=async(item,revision)=>(await svc.readWorkDocument(item,{revision})).document;
        const image=d=>d.data.blocks.find(b=>b.type==='image');
        const src0=await read(id,0),src1=await read(id,1),i0=await read(imported.id,0),i1=await read(imported.id,1),d=await read(dup.id,0);
        const origins=(await svc.listWorkVersions(imported.id)).versions.map(v=>v.origin);
        assert.deepEqual(origins,['user','import']);assert.equal((await svc.listWorkVersions(dup.id)).versions.length,1);
        assert.equal(i0.title,src0.title);assert.equal(i1.title,src1.title);assert.equal(i0.assets.length,1);assert.equal(i1.assets.length,1);assert.equal(src1.assets.length,3);assert.equal(d.assets.length,3);
        assert.equal(image(i0).id,image(i1).id);assert.notEqual(image(i0).id,image(src0).id);assert.notEqual(image(d).id,image(src1).id);
        assert.equal(image(d).alt,image(src1).alt);assert.equal(image(i1).alt,image(src1).alt);
        for(const [actual,expected] of [[i0,src0],[i1,src1],[d,src1]]){
            const before=expected.assets.find(a=>a.id===image(expected).assetId),after=actual.assets.find(a=>a.id===image(actual).assetId);
            assert.notEqual(after.id,before.id);assert.equal(after.hash,before.hash);
            for(const a of actual.assets){
                const blob=await store.read({itemId:actual.id,assetId:a.id,hash:a.hash});assert.equal(sha(blob.buffer),a.hash);
                const png=PNG.sync.read(blob.buffer);assert.equal(png.width,16);assert.equal(png.height,8);
                assert.equal(a.origin,actual===d?'converted':'import');assert(!src1.assets.some(b=>b.id===a.id));
            }
        }
        process.stdout.write(JSON.stringify({projects:rows.length,originalRevisions:2,importedRevisions:origins,importedMedia:[i0.assets[0].hash,i1.assets[0].hash],duplicatedMedia:d.assets.length,duplicateRevisions:1}));
    }else if(mode==='verify'){
        const {id}=JSON.parse(await readFile(path.join(profile,'fixture-source.json'),'utf8'));
        const latest=(await svc.readWorkDocument(id)).document;
        const before=(await svc.readWorkDocument(id,{revision:0})).document;
        const evidence=[];
        for(const [i,name] of ['head.musework','history.musework'].entries()){
            const expected=await createWorkProjectPackage({document:latest,includeHistory:i===1,history:[before],resolveAsset:async a=>(await store.read({itemId:id,assetId:a.id,hash:a.hash})).buffer});
            const native=await readFile(path.join(profile,name));
            assert.deepEqual(native,expected);
            const original=validateWorkProjectPackage(native);
            assert.equal(original.history.length,i);assert.equal(original.assets.length,i+1);
            evidence.push({name,sha256:sha(native),bytes:native.length,assets:original.assets.length,history:original.history.length});
        }
        process.stdout.write(JSON.stringify(evidence));
    }
}finally{await store.close();await svc.close();}
