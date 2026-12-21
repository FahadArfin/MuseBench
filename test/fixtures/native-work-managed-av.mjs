import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {realpath,readFile,mkdir} from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import path from 'node:path';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {discoverWorkMediaCapabilities,probeWorkMedia,createWorkMediaThumbnail} from '../../electron/work-media-worker.mjs';
const [dir,mode,kind]=process.argv.slice(-3);assert.equal(kind,'media-import');
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(dir),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const media=await realpath(path.join(process.env.MUSEBENCH_WORK_PRINT_PACKAGE,'runtime','media')),ffmpegPath=path.join(media,'ffmpeg.exe'),ffprobePath=path.join(media,'ffprobe.exe');
const capabilities=await discoverWorkMediaCapabilities({ffmpegPath,ffprobePath});assert(capabilities.mp4);
const names=['Local camera.mp4','Audio take.m4a','Sound cue.wav'],sha=b=>createHash('sha256').update(b).digest('hex');
await mkdir(projectsDir,{recursive:true});const unavailable=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(mode==='seed'){
    const run=(file,...args)=>{const r=spawnSync(ffmpegPath,['-v','error','-nostdin',...args,path.join(report,file)],{windowsHide:true,timeout:15000});assert.equal(r.status,0,r.stderr?.toString());};
    run(names[0],'-f','lavfi','-i','color=c=0x257F66:s=96x64:r=24:d=0.5','-f','lavfi','-i','sine=f=440:r=48000:d=0.5','-c:v','libx264','-pix_fmt','yuv420p','-c:a','aac','-shortest','-movflags','faststart');
    run(names[1],'-f','lavfi','-i','sine=f=660:r=48000:d=0.375','-c:a','aac','-movflags','faststart');
    run(names[2],'-f','lavfi','-i','sine=f=880:r=44100:d=0.250023','-c:a','pcm_s16le');
    const {itemId}=await service.createDocument({kind:'video',document:createWorkDocument('video',{title:'Managed originals'})});
    process.stdout.write(JSON.stringify({itemId,names}));
 }else if(mode==='verify'){
    const [{id}]=service.getState().items;const latest=await service.readWorkDocument(id);
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});
    try{
      assert.equal(latest.revision,3);const evidence=[];const {PNG}=createRequire(import.meta.url)('pngjs');
      for(const [i,name] of names.entries()){
        const selected=path.join(report,name),bytes=await readFile(selected),row=latest.document.assets[i];
        const expected=await probeWorkMedia({filePath:selected,capabilities});assert.equal(expected.decodable,true);assert.equal(row.duration,expected.duration);assert.equal(row.name,name);assert.equal(row.hash,sha(bytes));assert.equal(row.bytes,bytes.length);assert.deepEqual((await store.read({itemId:id,assetId:row.id,hash:row.hash})).buffer,bytes);
        assert.equal(row.mediaType,['video/mp4','audio/mp4','audio/wav'][i]);let meanDifference;
        if(i===0){
          assert.equal(row.width,expected.width);assert.equal(row.height,expected.height);
          const actual=PNG.sync.read((await store.read({itemId:id,assetId:row.id,hash:row.hash,thumbnail:true})).buffer);
          const reference=PNG.sync.read(await createWorkMediaThumbnail({filePath:selected,metadata:expected,maxThumbnailSize:256,capabilities}));
          assert.deepEqual([actual.width,actual.height],[reference.width,reference.height]);
          let diff=0;for(let p=0;p<actual.data.length;p+=4){for(let c=0;c<3;c++)diff+=Math.abs(actual.data[p+c]-reference.data[p+c]);}
          meanDifference=diff/(actual.width*actual.height*3);assert(meanDifference<4,JSON.stringify({meanDifference}));
        }else{assert.equal(row.width,undefined);await assert.rejects(store.read({itemId:id,assetId:row.id,hash:row.hash,thumbnail:true}));}
        const prior=await service.readWorkDocument(id,{revision:i});assert.equal(prior.document.assets.length,i);
        evidence.push({name,sha256:row.hash,bytes:row.bytes,duration:row.duration,thumbnailMeanDifference:meanDifference});
      }
      process.stdout.write(JSON.stringify({evidence}));
    }finally{await store.close();}
 }else throw Error('Unknown fixture mode');
}finally{await service.close();}
