import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {mkdir,realpath,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument,validateWorkDocument} from '../../src/shared/work-documents.mjs';
import {applyMotionOperation} from '../../src/shared/work-motion-operations.mjs';
import {applySlideOperation} from '../../src/shared/work-slide-operations.mjs';
import {adjustImage,resetImage} from '../../src/shared/work-image-operations.mjs';
import {applyDocumentOperation} from '../../src/shared/work-document-blocks.mjs';

const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-image-placement');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const fail=()=>{throw Error('Offline test');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const service=await createWorkService({dataDir,projectsDir,runtime});
const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});
const names=['Editorial image.png','Replacement image.png'],kinds=['design','image','slides','motion','document'];
try{
    if(mode==='seed'){
        const {PNG}=createRequire(import.meta.url)('pngjs');
        for(const [i,name] of names.entries()){
            const pic=new PNG({width:30,height:18});
            for(let p=0;p<pic.width*pic.height;p++)pic.data.set(i?[250,134,85,255]:[34,105,145,255],p*4);
            await writeFile(path.join(profile,name),PNG.sync.write(pic),{flag:'wx'});
        }
        const projects=[];
        for(const kind of kinds){
            const doc=createWorkDocument(kind,{title:'Image placement '+kind});
            if(kind==='slides')doc.data.theme={...doc.data.theme,fontFamily:'Georgia',color:'#643519',accent:'#604a91'};
            const created=await service.createDocument({kind,document:doc});
            projects.push({id:created.itemId,kind,title:doc.title});
        }
        process.stdout.write(JSON.stringify({projects,names}));
    }else if(mode==='verify'){
        const result=[];
        for(const item of service.getState().items){
            const head=await service.readWorkDocument(item.id),kind=head.document.kind;
            const read=async revision=>(await service.readWorkDocument(item.id,{revision})).document;
            const rev=(kind==='document'?4:['design','image'].includes(kind)?6:2);
            assert.equal(head.revision,rev);
            const prior=await read(1),placed=await read(2),source=prior.assets[0],sourceId=source.id;
            let expected=structuredClone(prior.data);
            if(kind==='document'){
                const afterId=prior.data.blocks[0]?.id;
                const block=placed.data.blocks.find(b=>b.type==='image');
                const desired={id:block.id,type:'image',assetId:sourceId,width:Math.min(320,expected.page.width-expected.page.marginLeft-expected.page.marginRight),height:180,alt:source.name};
                expected=applyDocumentOperation(expected,{type:'insertBlock',afterId,block:desired});
                const imported=await read(3);
                const replacement=applyDocumentOperation(expected,{type:'replaceBlock',blockId:desired.id,block:{...desired,assetId:imported.assets[1].id}});
                assert.deepEqual(head.document.data,replacement);
            }else{
                const field=kind==='slides'?'slides':kind==='motion'?'scenes':'artboards';
                const board=expected[field].find(s=>s.id===expected.activeArtboardId)??expected[field][0],newNode=placed.data[field].find(s=>s.id===board.id).nodes.at(-1);
                const p=kind==='slides'?[60,140,320,200]:kind==='motion'?[80,80,320,240]:[64,64,240,180];
                const node={id:newNode.id,type:'image',x:p[0],y:p[1],width:p[2],height:p[3],rotation:0,opacity:1,locked:false,hidden:false,assetId:sourceId};
                if(kind==='slides')node.style={fontFamily:expected.theme?.fontFamily||'Arial',fontSize:28,color:expected.theme?.color||'#172033',fill:expected.theme?.accent||'#5168E8'};
                if(kind==='motion')expected=applyMotionOperation(expected,{type:'replaceNodes',sceneId:board.id,nodes:[...board.nodes,node]});
                else if(kind==='slides')expected=applySlideOperation(expected,{type:'replaceNodes',slideId:board.id,nodes:[...board.nodes,node]});
                else board.nodes.push(node);
            }
            assert.deepEqual(placed.data,expected);
            if(['design','image'].includes(kind)){
                let previous=placed;
                const target=placed.data.artboards.find(b=>b.id===placed.data.activeArtboardId)??placed.data.artboards[0],nodeId=target.nodes.at(-1).id;
                for(let revision=3;revision<=6;revision++){
                    const next=await read(revision),expected=structuredClone(previous);
                    const board=expected.data.artboards.find(b=>b.id===target.id),index=board.nodes.findIndex(n=>n.id===nodeId),node=board.nodes[index];
                    const patch={crop:{x:.125,y:.25,width:.5,height:.5},brightness:-.2,contrast:1.4,saturation:.7,flipX:revision===3,flipY:revision===4,fit:revision===3?'cover':'contain',mask:revision===3?'rounded':'ellipse'};
                    board.nodes[index]=revision===6?{...node,locked:true}:revision===5?resetImage(node):adjustImage(node,patch);
                    assert.deepEqual(next.data,expected.data);assert.deepEqual(next.assets,placed.assets);
                    assert.equal(board.nodes[index].assetId,node.assetId);
                    previous=next;
                }
                assert.deepEqual(head.document,previous);
                assert.deepEqual((await read(0)).assets,[]);
            }
            assert.deepEqual(validateWorkDocument(head.document),head.document);
            assert.deepEqual(placed.assets,prior.assets);
            const originals=[];
            for(const asset of head.document.assets){
                const payload=await store.read({itemId:item.id,assetId:asset.id,hash:asset.hash});
                const physical=await readFile(path.join(profile,asset.name));
                assert.deepEqual(physical,payload.buffer);
                assert.equal(asset.hash,createHash('sha256').update(physical).digest('hex'));
                originals.push(asset.hash);
            }
            const list=await store.list({itemId:item.id,document:head.document});
            assert.equal(list.find(a=>a.id===head.document.assets.at(-1).id).usageCount,1);
            result.push({kind,revisions:rev+1,originals});
        }
        assert.equal(result.length,kinds.length);process.stdout.write(JSON.stringify(result));
    }else throw Error('Unknown fixture mode');
}finally{await store.close();await service.close();}
