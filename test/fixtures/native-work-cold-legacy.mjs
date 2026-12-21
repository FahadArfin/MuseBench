import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,readFile,realpath,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {artifactCsv,artifactMarkdown,artifactPrompt,demoArtifact,validateArtifact} from '../../src/shared/work-artifacts.mjs';

const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
const withinWork=parts.length===2 && /^a2-[a-f0-9]{32}$/.test(parts[0]) && parts[1]==='cold-legacy';
let withinSites=false;
if(!withinWork && process.env.CARGO_TARGET_DIR){
  const target=await realpath(process.env.CARGO_TARGET_DIR);
  const rel=path.relative(target,profile).split(path.sep);
  withinSites=rel.length===2 && /^ordinary-sites-[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(rel[0]) && rel[1]==='cold-legacy';
}
assert.ok(withinWork||withinSites,'Requires a generated disposable native Work or Sites fixture.');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir,projectsDir,runtime});
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
try {
  if(mode==='runtime-seed'||mode==='runtime-verify'){
    const {workRuntimeFixture}=await import('./native-work-runtime.mjs');
    const result=await workRuntimeFixture({mode,profile,dataDir,projectsDir,service});
    process.stdout.write(JSON.stringify(result));
  }else if(mode==='seed-refresh'){
    const pending=await service.dispatch({type:'create',kind:'dashboard',team:'finance',title:'Quarterly results',brief:'Describe the original records.',demo:false});
    assert.equal(pending.error,null);
    const artifact=demoArtifact('dashboard','finance');
    process.stdout.write(JSON.stringify({id:pending.activeId,artifact}));
  }else if(mode==='verify-refresh'){
    const rows=service.getState().items;
    assert.equal(rows.length,1);
    const item=service.getItem(rows[0].id),artifact=await service.getArtifact(item.id);
    assert.equal(item.title,'Quarterly results');
    assert.equal(artifact.title,'Final saved title');
    const manifest=JSON.parse(await readFile(path.join(dataDir,'manifest.json'),'utf8'));
    const record=manifest.items.find(r=>r.item.id===item.id);
    assert.equal(record.artifactUpdatedAt,item.updatedAt);
    const cache=await readFile(path.join(dataDir,'artifacts',item.id+'.json'));
    assert.deepEqual(JSON.parse(cache),artifact);
    process.stdout.write(JSON.stringify({hash:hash(cache),timestamp:record.artifactUpdatedAt}));
  }else if(mode==='seed-sources'){
    const state=await service.copyArtifact(demoArtifact('dashboard','operations'),'operations');
    assert.equal(state.error,null);
    const first=path.join(profile,'seed.csv');
    await writeFile(first,'Month,Total\r\nJan,2\r\n',{flag:'wx'});
    assert.equal((await service.addSources([first],{itemId:state.activeId})).error,null);
    const saved=service.getItem(state.activeId);
    assert.equal(saved.sources.length,1);
    process.stdout.write(JSON.stringify({id:saved.id,projectId:saved.projectId,taskId:saved.taskId}));
  }else if(mode==='verify-sources'){
    const selected=service.getState().items;
    assert.equal(selected.length,1);
    const item=service.getItem(selected[0].id);
    assert.equal(item.sources.length,3);
    assert.deepEqual(item.sources.map(s=>s.name),['seed.csv','q4-__ average.TXT','notes.md']);
    const [first,second,third]=item.sources;
    assert.equal(await readFile(path.join(projectsDir,'work-'+item.id,third.path),'utf8'),'Quarterly notes');
    const bytes=Buffer.from('City,Δ\r\nMontréal,42\r\n');
    assert.deepEqual(await readFile(path.join(projectsDir,'work-'+item.id,second.path)),bytes);
    assert.equal(second.bytes,bytes.length);
    assert.equal(second.path,'inputs/'+second.id+'-q4-___average.txt');
    const prompt=artifactPrompt({item,text:'Summarize the totals.',sources:item.sources});
    process.stdout.write(JSON.stringify({id:item.id,projectId:item.projectId,taskId:item.taskId,sourcePath:second.path,priorPath:first.path,promptSha256:hash(prompt)}));
  }else if(mode==='seed'||mode==='seed-conversions'){
    const rows=[];
    for(const kind of ['dashboard','motion','slides','document']){
      const raw={...demoArtifact(kind,'marketing'),title:'  Original '+kind+' 🧭  ',opaque:{preserve:'only in input'}};
      raw.summary='First\u0001 block 🧭\n第二 <&"\' # * | ` \\ >';
      if(kind==='dashboard'){
        raw.table={columns:['Text','Number'],rows:[['=formula',1e-7],['"quoted"',-0],['\ufeff  -one',-1e21],['line\r\nnext',10000]]};
        raw.charts[0].values=[-1e21,.00001,0];
        if(mode==='seed-conversions'){
          const huge={...raw.charts[0],title:'Beyond document chart range'};
          raw.charts[0]={...raw.charts[0],values:[-42,.00001,0]};raw.charts.push(huge);
        }
      }
      const artifact=validateArtifact(raw);
      const state=await service.copyArtifact(raw,'marketing');
      assert.equal(state.error,null);
      const id=state.activeId;
      assert.deepEqual(await service.getArtifact(id),artifact);
      const exports={md:artifactMarkdown(artifact),csv:artifactCsv(artifact),json:JSON.stringify(artifact,null,2)+'\n'};
      rows.push({id,raw,hash:hash(JSON.stringify(artifact)),exports:Object.fromEntries(Object.entries(exports).map(([format,text])=>[format,hash(text)]))});
    }
    process.stdout.write(JSON.stringify(rows));
  }else if(mode==='verify-conversions'){
    const {convertLegacyWorkArtifact}=await import('../../src/work/legacy-conversions.mjs');
    const {convertArtifactSelection}=await import('../../src/work/artifact-conversions.mjs');
    const {createWorkConversionReportStore,validateWorkConversionReport}=await import('../../src/work/conversion-reports.mjs');
    const reports=createWorkConversionReportStore({rootDir:path.join(dataDir,'studio','conversion-reports')});
    const canonical=document=>{
      const data=structuredClone(document.data),ids=new Map();
      const walk=(v,fn)=>{if(Array.isArray(v))v.forEach(x=>walk(x,fn));else if(v&&typeof v==='object'){fn(v);Object.values(v).forEach(x=>walk(x,fn));}};
      walk(data,v=>{if(v.id){assert(!ids.has(v.id));ids.set(v.id,'object-'+ids.size);}});
      walk(data,v=>{for(const [k,x] of Object.entries(v))if((k==='id'||k.endsWith('Id'))&&ids.has(x))v[k]=ids.get(x);});
      return data;
    };
    try{
      const rows=service.getState().items,originals=rows.filter(i=>i.documentVersion!==2),copies=rows.filter(i=>i.documentVersion===2);
      assert.equal(originals.length,4);assert.equal(copies.length,9);const summary=[];
      const dash=originals.find(i=>i.kind==='dashboard'),dashboard=await service.getArtifact(dash.id);
      assert.throws(()=>convertArtifactSelection({artifact:dashboard,selection:{type:'chart',index:dashboard.charts.length-1},targetKind:'document',sourceItemId:dash.id}),/expected number/);
      for(const copy of copies){
        const record=(await reports.read(copy.id)).report,source=originals.find(i=>i.id===record.sourceItemId);assert.ok(source);
        const artifact=await service.getArtifact(source.id);const actual=(await service.readWorkDocument(copy.id)).document;
        assert.equal(artifact.title,'  Original '+artifact.kind+' 🧭  ');assert.notEqual(actual.id,source.id);
        let expected,meta;
        if(artifact.kind==='dashboard'){
          const type=record.conversion.startsWith('dashboard-chart-')?'chart':'table';
          expected=convertArtifactSelection({artifact,selection:type==='chart'?{type,index:0}:{type},targetKind:copy.kind,sourceItemId:source.id,sourceRevision:0});
          meta={sourceItemId:source.id,sourceRevision:0,conversion:artifact.kind+'-'+type+'-to-'+copy.kind,attributions:artifact.sources.map(s=>s.name+': '+s.detail),losses:['Only the selected chart or table is copied; the original artifact remains unchanged.']};
        }else{const r=convertLegacyWorkArtifact(artifact,{itemId:source.id});expected=r.document;meta=r.report;}
        assert.deepEqual(record,validateWorkConversionReport(meta));assert.equal(actual.title,expected.title);assert.equal(copy.title,expected.title);
        assert.equal(actual.kind,expected.kind);assert.deepEqual(canonical(actual),canonical(expected));assert.deepEqual(actual.assets,[]);assert.equal(actual.revision,0);
        assert.equal((await service.listWorkVersions(copy.id)).versions.length,1);summary.push({conversion:record.conversion,notes:record.notes.length,losses:record.losses.length});
      }
      assert.equal(new Set(summary.map(s=>s.conversion)).size,9);process.stdout.write(JSON.stringify(summary));
    }finally{await reports.close();}
  }else if(mode==='verify'){
    const state=service.getState();
    assert.equal(state.error,null);
    const copies=state.items.filter(r=>r.team==='engineering');
    assert.equal(copies.length,4);
    for(const item of copies){
      const source=state.items.find(row=>row.team==='marketing' && row.kind===item.kind);
      const artifact=await service.getArtifact(item.id);
      assert.deepEqual(artifact,await service.getArtifact(source.id));
      assert.equal(item.title,artifact.title.trim());
      assert.notEqual(item.projectId,source.projectId);assert.notEqual(item.taskId,source.taskId);
      const selected=await service.dispatch({type:'select',id:item.id});
      assert.equal(selected.error,null);
      assert.equal(selected.task.request,'Revise this private copy of the shared artifact. Publishing back to its space is a separate action.');
      const bytes=Buffer.from(JSON.stringify(artifact));
      assert.deepEqual(await readFile(path.join(projectsDir,'work-'+item.id,'work-artifact.json')),bytes);
      assert.deepEqual(await readFile(path.join(dataDir,'artifacts',item.id+'.json')),bytes);
    }
    process.stdout.write(JSON.stringify({originals:4,copies:4}));
  }else throw Error('Unknown fixture action');
}finally{await service.close();}
