import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createWorkConversionReportStore,validateWorkConversionReport} from '../../src/work/conversion-reports.mjs';
import {convertWorkDocument} from '../../src/work/conversions.mjs';
const [dir,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(dir),parts=path.relative(root,profile).split(path.sep);assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-conversion');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});const fail=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const svc=await createWorkService({dataDir,projectsDir,runtime});
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYI+oIAAJzAQMIe05zAAAAAElFTkSuQmCC','base64');
const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>({width:1,height:1,thumbnail:buffer})});
const reports=createWorkConversionReportStore({rootDir:path.join(dataDir,'studio','conversion-reports')});
const hash=b=>createHash('sha256').update(b).digest('hex');
function canonical(doc){
    const map=new Map(doc.assets.map((a,i)=>[a.id,'asset-'+i])),groups=new Map();let counter=0;
    const walk=(v,fn)=>{if(Array.isArray(v))v.forEach(x=>walk(x,fn));else if(v&&typeof v==='object'){fn(v);Object.values(v).forEach(x=>walk(x,fn));}};
    const data=structuredClone(doc.data);
    walk(data,v=>{if(typeof v.id==='string'){assert(!map.has(v.id));map.set(v.id,'object-'+counter++);}if(typeof v.groupId==='string'&&!groups.has(v.groupId))groups.set(v.groupId,'group-'+groups.size);});
    walk(data,v=>{for(const [k,x] of Object.entries(v)){if(k==='groupId')v[k]=groups.get(x);else if(typeof x==='string'&&(k==='id'||k.endsWith('Id'))&&map.has(x))v[k]=map.get(x);}});
    return data;
}
try{
    if(mode==='seed'){
        const ids={};
        for(const k of ['document','slides','design','image']){
            const doc=createWorkDocument(k,{title:'Source '+k});const a=await store.importBytes({itemId:doc.id,name:'Cover.png',mediaType:'image/png',buffer:png});doc.assets=[a];
            const shape={id:'copy-shape',type:'shape',shape:'rect',x:25,y:30,width:222,height:86,rotation:7,opacity:.86,locked:false,hidden:false,style:{fill:'#0368b0'},groupId:'original-group'};
            const image={id:'copy-image',type:'image',assetId:a.id,x:16,y:10,width:130,height:80,rotation:0,opacity:1,locked:false,hidden:false,groupId:'original-group'};
            const text={id:'copy-text',type:'text',text:'Readable Ω',x:32,y:50,width:220,height:64,rotation:0,opacity:1,locked:false,hidden:false,style:{fontSize:26,color:'#332211'}};
            if(k==='document'){doc.data.blocks=[{id:'h',type:'heading',level:1,runs:[{text:'Café'}]},{id:'p',type:'paragraph',runs:[{text:'A marked paragraph '.repeat(77),bold:true}],source:{label:'Source ledger',url:'https://example.test/reference'}},{id:'page',type:'pageBreak'},{id:'pic',type:'image',assetId:a.id,width:360,height:300,alt:'Cover'},{id:'t',type:'table',columns:['A','B'],rows:Array.from({length:11},(_,i)=>[String(i),'two'])}];}
            else if(k==='slides'){doc.data.slides=[{id:'title-slide',name:'Opening',notes:'Speaker notes Ω',background:'#1C395A',nodes:[shape,image,text]},{id:'hidden-slide',name:'Hidden',notes:'Do not copy',hidden:true,background:'#FFFFFF',nodes:[]},{id:'last-slide',name:'Final',notes:'Second attribution',background:'#EFC21A',nodes:[]}];}
            else{Object.assign(doc.data.artboards[0],{name:'Cover',background:'#34415c',nodes:[shape,image,text]});}
            ids[k]=(await svc.createDocument({kind:k,document:doc})).itemId;
        }
        process.stdout.write(JSON.stringify(ids));
    }else{
        const items=svc.getState().items;assert.equal(items.length,10);const result=[];
        for(const [source,target,copyMedia,surfaceIds] of [['document','slides',true],['slides','design',true],['slides','motion',true,['title-slide']],['slides','video',true],['design','motion',true],['image','motion',false]]){
            const src=items.find(i=>i.title==='Source '+source);const original=(await svc.readWorkDocument(src.id)).document;
            const exp=convertWorkDocument(original,{kind:target,copyMedia,template:'classic',surfaceIds});
            const row=items.find(i=>i.title===exp.document.title);const next=(await svc.readWorkDocument(row.id)).document;
            assert.equal(next.kind,target);assert.equal(next.revision,0);assert.notEqual(next.id,src.id);assert.deepEqual(canonical(next),canonical(exp.document));
            assert.equal(next.assets.length,exp.document.assets.length);for(const a of next.assets){assert.equal(a.origin,'converted');assert(!original.assets.some(x=>x.id===a.id));const blob=await store.read({itemId:next.id,assetId:a.id,hash:a.hash});assert.equal(hash(blob.buffer),hash(png));}
            const info=await reports.read(next.id);assert.deepEqual(info.report,validateWorkConversionReport(exp.report));assert.equal((await svc.listWorkVersions(next.id)).versions.length,1);
            result.push({source,target,assets:next.assets.length,notes:info.report.losses.length,attributions:info.report.attributions.length});
        }
        process.stdout.write(JSON.stringify(result));
    }
}finally{await reports.close();await store.close();await svc.close();}
