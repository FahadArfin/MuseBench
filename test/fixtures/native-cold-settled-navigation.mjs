import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const [mode,dataDir,projectsDir,id]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const edited='Δ 😀\nAn original file change.\n';
if(mode==='edit-source'){
  const workspace=join(projectsDir,'deuxième');
  await writeFile(join(workspace,'note.md'),edited);
  const controller=await createController(options);
  try{
    const {activeProject,task}=controller.getState();
    assert.equal(task.id,id);
    assert.equal(activeProject.root,workspace);
    assert.equal(task.changes.find(row=>row.path==='note.md')?.after,edited);
  }finally{await controller.close();}
}else {
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
  let task;
  try {
    task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(app.task,task);
    assert.equal(task.runtimeComplete,true);
    assert.ok(task.runs.some(r=>r.status==='completed'));
    assert.ok(task.messages.some(m=>m.id.startsWith('runtime:')));
    if(mode==='capture'){
      delete task.updatedAt;
      delete task.queueHold;
      delete task.queuePaused;
      const record={task};
      for(const table of ['execution_receipts','run_changes','chat_history','history_terms','activity_inbox','analytics_events']){
        record[table]=db.prepare('SELECT * FROM '+table+' WHERE task_id=? ORDER BY rowid').all(id);
      }
      record.draft=db.prepare('SELECT * FROM code_drafts WHERE draft_key=?').all(task.projectId+':'+id);
      process.stdout.write(createHash('sha256').update(JSON.stringify(record)).digest('hex'));
    }else {
      assert.equal(mode,'verify-changes');
      assert.equal(task.changes.length,1);
      const [change]=task.changes;
      assert.equal(change.path,'note.md');
      assert.equal(change.status,'modified');
      assert.equal(change.before,'Δ 😀\n');
      assert.equal(change.after,edited);
      assert.equal(change.additions,1);
      assert.equal(change.deletions,0);
      assert.equal(change.approximate,false);
      assert.equal(task.revision,change.revision);
      assert.notEqual(task.baselineRevision,task.revision);
      assert.equal(task.acceptedRevision,null);
    }
  }finally{db.close();}
  if(mode==='verify-changes'){
    const controller=await createController(options);
    try {
      const opened=controller.getState();
      assert.equal(opened.task.id,id);
      assert.deepEqual(opened.task.changes,task.changes);
      assert.deepEqual(opened.task.runs,task.runs);
      assert.deepEqual(opened.task.nativeUsage,task.nativeUsage);
    }finally{await controller.close();}
  }
}
