import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {demoArtifact,artifactPrompt} from '../../src/shared/work-artifacts.mjs';

const userTexts=['Update the private Work fixture Ω.','Stop this private Work fixture Ω.'];
export async function workRuntimeFixture({mode,profile,dataDir,projectsDir,service}){
  const marker=path.join(profile,'work-runtime-fixture.json');
  if(mode==='runtime-seed'){
    const first=await service.copyArtifact(demoArtifact('dashboard','operations'),'operations');
    assert.equal(first.error,null);
    const id=first.activeId;
    const file=path.join(profile,'figures.csv');
    await writeFile(file,'month,total\r\nApril,23\r\n',{flag:'wx'});
    assert.equal((await service.addSources([file],{itemId:id})).error,null);
    const item=service.getItem(id);
    const second=await service.copyArtifact(demoArtifact('document','marketing'),'marketing');
    assert.equal(second.error,null);assert.notEqual(second.activeId,id);
    const data={id,task:item.taskId,project:item.projectId,other:second.activeId,otherTask:second.task.id,
      otherArtifact:await service.getArtifact(second.activeId),source:item.sources[0].path};
    await writeFile(marker,JSON.stringify(data),{flag:'wx'});
    // Only this read-back marker allows the fixed disposable CLI to alter its own fixture output.
    await writeFile(path.join(profile,'work-runtime-selected.txt'),'work-'+id,{flag:'wx'});
    return {id,other:data.other,prompts:userTexts.map(text=>artifactPrompt({item,text,sources:item.sources}))};
  }
  assert.equal(mode,'runtime-verify');
  const expected=JSON.parse(await readFile(marker,'utf8'));const current=service.getState();
  assert.equal(current.activeId,expected.id);assert.equal(current.item.projectId,expected.project);
  assert.equal(current.task.id,expected.task);assert.equal(current.runtime.permissionVerified,false);
  assert.deepEqual(await service.getArtifact(expected.other),expected.otherArtifact);
  assert.equal(current.artifact.title,'Fixture updated by restricted Work');
  assert.deepEqual(current.artifact.metrics,[{label:'April total',value:'23'}]);
  assert.equal(await readFile(path.join(projectsDir,'work-'+expected.id,expected.source),'utf8'),'month,total\r\nApril,23\r\n');
  const db=new DatabaseSync(path.join(dataDir,'controller','musebench.sqlite'),{readOnly:true});
  try{
    const receipts=db.prepare("SELECT json FROM execution_receipts WHERE task_id=? ORDER BY rowid").all(expected.task).map(v=>JSON.parse(v.json));
    assert.equal(receipts.length,2);assert.deepEqual(receipts.map(r=>r.result),['completed','cancelled']);
    assert.deepEqual(receipts.map(r=>r.acceptance),['accepted','accepted']);
    assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(expected.otherTask).n,0);
    const manifest=JSON.parse(await readFile(path.join(dataDir,'manifest.json'),'utf8'));
    const row=manifest.items.find(r=>r.item.id===expected.id);
    for(const [idx,r] of receipts.entries()){
      assert.equal(r.phase,'settled');assert.equal(r.cleanup,'confirmed');
      assert.equal(row.prompts[r.id],userTexts[idx]);
      assert.equal(current.task.messages.find(m=>m.id===r.id).text,userTexts[idx]);
      assert.equal(current.task.runs.find(run=>run.promptId===r.id).prompt,userTexts[idx]);
      const raw=db.prepare("SELECT text FROM chat_history WHERE task_id=? AND message_id=? AND role='user'").get(expected.task,r.id);
      assert.equal(raw.text,artifactPrompt({item:current.item,text:userTexts[idx],sources:current.item.sources}));
      assert.deepEqual(r.nativeWorkRequest,{itemId:expected.id,display:userTexts[idx]});
    }
    const saved=db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(expected.task,receipts[0].id);
    const changes=JSON.parse(saved.json);
    assert.equal(changes.status,'complete');
    assert.ok(changes.files.some(row=>row.path==='work-artifact.json'));
    assert.ok(current.task.messages.some(m=>m.role==='assistant'&&m.text==='Pinned inert answer Ω.'));
    return {accepted:receipts.length,changes:changes.files.length};
  }finally{db.close();}
}
