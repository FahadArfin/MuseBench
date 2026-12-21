import assert from 'node:assert/strict';
import {mkdir,readFile,realpath,stat} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {WORK_EXAMPLES,WORK_TEMPLATES,createWorkDraft} from '../../src/shared/work-catalog.mjs';
import {demoArtifact} from '../../src/shared/work-artifacts.mjs';
import {validateRunOptions} from '../../src/shared/run-options.mjs';

const [dir,mode]=process.argv.slice(2);
const base=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(dir), parts=path.relative(base,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-business');
const projectsDir=path.join(profile,'new-projects','musebench-native-workspaces'),dataDir=path.join(profile,'source-data','work');
await mkdir(projectsDir,{recursive:true});
const unavailable=()=>{throw Error('Offline business fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable};
const service=await createWorkService({projectsDir,dataDir,runtime});
const options={reasoning:'minimal',approval:'auto'};
try {
  if(mode==='seed'){
    const seeded=await service.dispatch(createWorkDraft(WORK_TEMPLATES.find(t=>t.id==='sales-slides'),options));
    assert.equal(seeded.error,null);process.stdout.write(JSON.stringify(seeded.item.id));
  }else if(mode==='verify'){
    const initial=service.getState().items;
    const catalog=JSON.parse(await readFile(new URL('../../rust/crates/musebench-core/src/work/business_catalog.json',import.meta.url)));
    assert.deepEqual(catalog,[...WORK_EXAMPLES,...WORK_TEMPLATES]);
    assert.equal(initial.length,12);
    let samples=0,pending=0;
    for(const item of initial){
      const t=(item.demo?WORK_EXAMPLES:WORK_TEMPLATES).find(e=>e.title===item.title);
      const custom='Questions for tomorrow Ω\nKeep the original evidence, including 😀.';
      const brief=t?.brief??custom;
      if(!t){assert.equal(item.title,custom.split('\n')[0]);assert.equal(item.team,'sales');assert.equal(item.kind,'document');}
      const selected=await service.dispatch({type:'select',id:item.id});
      assert.equal(selected.error,null);assert.equal(selected.item.id,item.id);
      assert.equal(selected.task.id,item.taskId);assert.equal(selected.task.projectId,item.projectId);
      assert.equal(selected.task.request,brief);assert.equal(selected.task.title,brief.slice(0,100));
      assert.deepEqual(selected.task.runOptions,validateRunOptions(options));
      assert.deepEqual(selected.task.runs,[]);assert(selected.task.messages.every(m=>m.role==='system'));
      const workspace=path.join(projectsDir,'work-'+item.id),cache=path.join(dataDir,'artifacts',item.id+'.json'),source=path.join(workspace,'work-artifact.json');
      const art=await service.getArtifact(item.id);
      if(item.demo){
        samples++;const expected=demoArtifact(item.kind,item.team);assert.deepEqual(art,expected);
        assert.deepEqual(JSON.parse(await readFile(source)),expected);assert.deepEqual(await readFile(source),await readFile(cache));
        assert(selected.artifactUpdatedAt);
      } else {
        pending++;assert.equal(art,null);assert.equal(selected.artifactUpdatedAt,null);
        for(const file of [source,cache])await assert.rejects(stat(file),{code:'ENOENT'});
      }
    }
    assert.equal(samples,6);assert.equal(pending,6);
    process.stdout.write(JSON.stringify({samples,pending,sourceCatalogEntries:catalog.length,options,runtimeLaunches:0}));
  }else throw Error('Invalid action');
}finally{await service.close();}
