import assert from 'node:assert/strict';
import {mkdir,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {applyMotionOperation,sampleMotionScene} from '../../src/shared/work-motion-operations.mjs';
const [dir,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(dir),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-animation');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});const fail=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
    if(mode==='seed'){
        const doc=createWorkDocument('motion',{title:'Saved animation'});const base={id:'rect',type:'shape',shape:'rect',x:12,y:8,width:80,height:30,rotation:0,opacity:0.85,locked:false,hidden:false,style:{fill:'#167fba'}};
        const scene={id:'opening',name:'Opening',sourceId:'imported-opening',startTicks:0,durationTicks:1500,background:'#ffffff',nodes:[{...base,sourceId:'original-rect'},{...base,id:'locked',locked:true},{...base,id:'hidden',hidden:true}],tracks:[{id:'old-track',nodeId:'rect',property:'x',keyframes:[{id:'old-key',tick:0,value:12,easing:'linear'}]}]};
        scene.tracks.push({id:'paged-y-track',nodeId:'rect',property:'y',keyframes:Array.from({length:12},(_,i)=>({id:`y-key-${i}`,tick:i*100,value:i*4,easing:'linear'}))},{id:'locked-track',nodeId:'locked',property:'x',keyframes:[{id:'locked-key',tick:0,value:12,easing:'linear'}]},{id:'hidden-track',nodeId:'hidden',property:'x',keyframes:[{id:'hidden-key',tick:0,value:12,easing:'linear'}]});
        scene.nodes.push({...base,id:'existing-chart',type:'chart',sourceId:'source-chart',chart:{type:'line',title:'Original chart',labels:['A,original','B','C'],values:[1,2,3]}});
        delete scene.nodes.at(-1).shape;
        scene.tracks.push({id:'chart-opacity',nodeId:'existing-chart',property:'opacity',keyframes:[{id:'chart-alpha',tick:0,value:.7,easing:'linear'}]});
        doc.data={...doc.data,durationTicks:2500,scenes:[scene,{id:'second',name:'Second',startTicks:1800,durationTicks:700,background:'#1b2330',nodes:[],tracks:[]}]};
        const made=await service.createDocument({kind:'motion',document:doc});
        const sampled=sampleMotionScene(doc.data,550,{loop:false}).nodes.find(n=>n.id==='rect');
        process.stdout.write(JSON.stringify({id:made.itemId,at550:{x:sampled.x,y:sampled.y,rotation:sampled.rotation,opacity:sampled.opacity,scaleX:1,scaleY:1}}));
    }else{
        const id=service.getState().items.find(i=>i.title==='Saved animation').id;
        let prev=(await service.readWorkDocument(id,{revision:0})).document;const initial=structuredClone(prev);
        let key,track,addedShape,addedChart;const snapshots=[];
        for(let revision=1;revision<=15;revision++){
            const next=(await service.readWorkDocument(id,{revision})).document;
            let op=[null,{type:'settings',fps:24},{type:'settings',loop:true},{type:'sceneDuration',durationTicks:2000},{type:'setKeyframe',tick:250,property:'x',value:42,easing:'ease-in'},{type:'setKeyframe',tick:250,property:'x',value:64,easing:'ease-in-out'},{type:'moveKeyframe',trackId:track,keyframeId:key,tick:750},{type:'preset',preset:'fade'},{type:'deleteKeyframe',trackId:track,keyframeId:key},{type:'setKeyframe',property:'y',tick:900,value:123.5,easing:'step'},{type:'setKeyframe',property:'y',tick:900,value:123.5,easing:'ease-out'}][revision];
            if(revision===11||revision===12){
                const added=next.data.scenes[0].nodes.filter(n=>!prev.data.scenes[0].nodes.some(p=>p.id===n.id));assert.equal(added.length,1);
                const type=revision===11?'shape':'chart',id=added[0].id;
                const node={id,type,x:80,y:80,width:320,height:160,rotation:0,opacity:1,locked:false,hidden:false,...(type==='chart'?{chart:{type:'bar',labels:['A','B','C'],values:[20,45,30]},style:{fill:'#5c79e5'}}:{shape:'rect',style:{fill:'#5c79e5'}})};
                op={type:'replaceNodes',nodes:[...prev.data.scenes[0].nodes,node]};if(type==='shape')addedShape=id;else addedChart=id;
            }
            if(revision===13)op={type:'setKeyframe',nodeId:addedChart,property:'x',tick:0,value:120,easing:'ease-in'};
            if(revision===14||revision===15){
                const nodeId=revision===14?'existing-chart':addedChart;
                const labels=revision===14?prev.data.scenes[0].nodes.find(n=>n.id===nodeId).chart.labels:' Café 🧭 ,,第二\t'.split(',');
                const values=(revision===14?' 0x10 , -2.5e1 ,\t':'0b11,0o10,+.5').split(',').map(Number);
                op={type:'replaceNodes',nodes:prev.data.scenes[0].nodes.map(n=>n.id===nodeId?{...n,chart:{...n.chart,labels,values}}:n)};
                assert.deepEqual(next.data.scenes[0].tracks,prev.data.scenes[0].tracks);
                const before=prev.data.scenes[0].nodes.find(n=>n.id===nodeId),after=next.data.scenes[0].nodes.find(n=>n.id===nodeId);
                assert.deepEqual({...after,chart:before.chart},before);
            }
            const expected=applyMotionOperation(prev.data,{sceneId:'opening',nodeId:'rect',...op}),seen=new Set(prev.data.scenes.flatMap(s=>s.tracks.flatMap(t=>[t.id,...t.keyframes.map(k=>k.id)])));
            // Only newly allocated IDs may differ between the two independent implementations.
            for(const t of expected.scenes[0].tracks){
                const actual=next.data.scenes[0].tracks.find(a=>a.nodeId===t.nodeId&&a.property===t.property);
                if(!seen.has(t.id)){assert(!seen.has(actual.id));t.id=actual.id;}
                for(const k of t.keyframes){const item=actual.keyframes.find(a=>a.tick===k.tick);if(!seen.has(k.id)){assert(!seen.has(item.id));k.id=item.id;}}
            }
            if(revision>=9&&revision<=10){
                const before=prev.data.scenes[0].tracks.find(t=>t.id==='paged-y-track'),after=next.data.scenes[0].tracks.find(t=>t.id==='paged-y-track');
                assert.equal(after.nodeId,before.nodeId);assert.equal(after.id,before.id);
                assert.deepEqual(after.keyframes.map(k=>k.id),before.keyframes.map(k=>k.id));
                for(const k of before.keyframes)if(k.id!=='y-key-9')assert.deepEqual(after.keyframes.find(a=>a.id===k.id),k);
                assert.equal(after.keyframes.find(k=>k.id==='y-key-9').tick,900);
                assert.notEqual(sampleMotionScene(next.data,950,{loop:false}).nodes[0].y,sampleMotionScene(prev.data,950,{loop:false}).nodes[0].y);
            }
            assert.deepEqual(next.data,expected);assert.deepEqual(next.assets,initial.assets);
            if(revision===4){track=next.data.scenes[0].tracks[0].id;key=next.data.scenes[0].tracks[0].keyframes.find(k=>k.tick===250).id;}
            assert.deepEqual(sampleMotionScene(next.data,600,{loop:false}),sampleMotionScene(expected,600,{loop:false}));snapshots.push(next.revision);prev=next;
        }
        assert.deepEqual((await service.readWorkDocument(id)).document,prev);assert.deepEqual((await service.readWorkDocument(id,{revision:0})).document,initial);
        process.stdout.write(JSON.stringify({snapshots,oldKey:prev.data.scenes[0].tracks[0].keyframes[0].id,otherSceneStart:prev.data.scenes[1].startTicks,sourceId:prev.data.scenes[0].nodes[0].sourceId}));
    }
}finally{await service.close();}
