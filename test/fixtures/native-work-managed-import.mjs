import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {mkdir,realpath,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-media-intake');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces'),assetRoot=path.join(dataDir,'studio','assets');
await mkdir(projectsDir,{recursive:true});const fail=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const service=await createWorkService({dataDir,projectsDir,runtime});const store=createWorkAssetStore({rootDir:assetRoot});
const {PNG}=createRequire(import.meta.url)('pngjs'),names=['Original café.png','Second take.png'];
const digest=b=>createHash('sha256').update(b).digest('hex');
try{
 if(mode==='seed'){
    for(const [i,name] of names.entries()){
        const img=new PNG({width:384,height:192});for(let p=0;p<img.width*img.height;p++)img.data.set(i?[190,20,26,255]:[24,175,61,255],p*4);
        await writeFile(path.join(profile,name),PNG.sync.write(img),{flag:'wx'});
    }
    const doc=createWorkDocument('video',{title:'Imported footage'});
    const result=await service.createDocument({kind:'video',document:doc});process.stdout.write(JSON.stringify({id:result.itemId,names}));
 }else{
    const [{id}]=service.getState().items;const latest=await service.readWorkDocument(id);
    if(mode==='favorite'){
        assert.equal(latest.revision,1);const [source]=latest.document.assets;await store.setFavorite({itemId:id,assetId:source.id,favorite:true});
        process.stdout.write(JSON.stringify(source));
    }else if(mode==='verify'){
        assert.equal(latest.revision,4);
        const first=(await service.readWorkDocument(id,{revision:1})).document;
        const duplicate=(await service.readWorkDocument(id,{revision:2})).document;
        const third=(await service.readWorkDocument(id,{revision:3})).document;
        assert.deepEqual(duplicate.assets,first.assets);assert.deepEqual(latest.document.assets,third.assets);
        assert.deepEqual(first.data,third.data);assert.deepEqual((await service.readWorkDocument(id,{revision:0})).document.assets,[]);
        const [initial]=first.assets,[relinked]=third.assets;assert.equal(initial.id,relinked.id);assert.notEqual(initial.hash,relinked.hash);
        const thumbnails=[];
        for(const [i,source] of [initial,relinked].entries()){
            const original=await readFile(path.join(profile,names[i]));const held=await store.read({itemId:id,assetId:source.id,hash:source.hash});
            assert.deepEqual(held.buffer,original);assert.equal(source.hash,digest(original));assert.deepEqual(held.asset,source);
            assert.equal(source.width,384);assert.equal(source.height,192);assert.equal(source.origin,'import');assert.equal(source.name,names[i]);assert.equal(source.storageRef,'originals/'+source.hash+'.png');
            const thumbnail=await store.read({itemId:id,assetId:source.id,hash:source.hash,thumbnail:true});const raster=PNG.sync.read(thumbnail.buffer);
            assert.equal(raster.width,256);assert.equal(raster.height,128);assert.deepEqual([...raster.data.subarray(0,4)],i?[190,20,26,255]:[24,175,61,255]);thumbnails.push(digest(thumbnail.buffer));
        }
        const [current]=await store.list({itemId:id,document:latest.document});assert.equal(current.hash,relinked.hash);assert.equal(current.favorite,true);assert.equal(current.missing,false);assert.equal(current.usageCount,1);
        const pointer=JSON.parse(await readFile(path.join(dataDir,'documents',digest(id),'revisions.json'),'utf8'));
        assert.deepEqual(pointer.history.slice(1).map(r=>r.origin),['import','import','import','user']);
        const index=JSON.parse(await readFile(path.join(assetRoot,id,'assets','catalog.json'),'utf8'));assert.equal(index.history.length,1);assert.equal(index.assets.length,1);
        process.stdout.write(JSON.stringify({hashes:[initial.hash,relinked.hash],thumbnails,revisions:pointer.history.map(r=>r.revision),usage:current.usageCount}));
    }else if(mode==='external-checkpoint'){
        await service.checkpointWorkVersion({itemId:id,name:'Original editor checkpoint'});process.stdout.write('{}');
    }else if(mode==='verify-versions'){
        assert.equal(latest.revision,7);const saved=await service.listWorkVersions(id);assert.equal(saved.recovered,false);assert.equal(saved.versions.length,8);assert.equal(saved.versions[5].name,'A named cut – قبل');assert.equal(saved.versions[6].name,'Original editor checkpoint');assert.equal(saved.versions[7].origin,'restore');assert.equal(saved.versions[7].current,true);
        const old=(await service.readWorkDocument(id,{revision:1})).document,prior=(await service.readWorkDocument(id,{revision:6})).document;
        assert.deepEqual(latest.document,{...old,revision:7,updatedAt:latest.document.updatedAt,createdAt:prior.createdAt});assert.equal(prior.title,'Temporary title');assert.equal(service.getItem(id).title,old.title);
        const ref=latest.document.assets[0];const original=await readFile(path.join(profile,names[0]));assert.deepEqual((await store.read({itemId:id,assetId:ref.id,hash:ref.hash})).buffer,original);
        process.stdout.write(JSON.stringify({restored:latest.revision,source:old.revision,name:saved.versions[5].name,historicalOriginal:ref.hash}));
    }else if(mode==='external-favorite'){
        await store.setFavorite({itemId:id,assetId:latest.document.assets[1].id,favorite:true});process.stdout.write('{}');
    }else if(mode==='verify-catalog'){
        assert.equal(latest.revision,5);assert.equal(latest.document.assets.length,2);
        const [used,spare]=latest.document.assets;assert.equal(used.name,names[1]);assert.equal(spare.name,names[0]);
        const rows=await store.list({itemId:id,document:latest.document});assert.equal(rows.length,1);assert.equal(rows[0].name,'Camera roll – café');assert.equal(rows[0].favorite,false);assert.equal(rows[0].usageCount,1);
        const original=await readFile(path.join(profile,names[0]));assert.deepEqual((await store.read({itemId:id,assetId:spare.id,hash:spare.hash})).buffer,original);
        const hidden=await store.describe({itemId:id,assetId:spare.id,hash:spare.hash});assert.equal(typeof hidden.deletedAt,'string');
        assert.equal((await service.readWorkDocument(id,{revision:4})).document.assets[0].name,names[1]);
        process.stdout.write(JSON.stringify({retainedRevision:latest.revision,name:rows[0].name,favorite:rows[0].favorite,usageCount:rows[0].usageCount,retainedHiddenOriginal:spare.hash}));
    }else throw Error('Unknown fixture mode');
 }
}finally{await store.close();await service.close();}
