import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';
const [action,dataDir,projectsDir,taskId]=process.argv.slice(2);
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
try {
 const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
 if(action==='seed'){
  task.goal={objective:'Retain the saved goal',status:'active',driver:{armed:false,reason:'Paused'}};
  db.exec('BEGIN IMMEDIATE');
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(task));
  db.exec('COMMIT');
 } else {
  assert.deepEqual(task.compactionReceipts.map(r=>r.status),['compacted','noop','rejected','unknown']);
  assert.equal(task.compactionReceipts[0].itemId,'new-manual');
  assert.equal(task.compactionReceipts[0].tokensAfter,100);
  assert.deepEqual(task.contextCompactions.map(r=>r.itemId),['old-context','auto','new-manual']);
  assert.equal(task.goal.driver.reason,'Manual compaction');
  assert.equal(task.goal.driver.armed,false);
  assert.equal(task.runs.length,1);
  assert.equal(db.prepare('SELECT COUNT(*) AS n FROM execution_receipts WHERE task_id=?').get(taskId).n,1);
 }
}finally{db.close();}
if(action==='verify'){
 const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
 try {assert.deepEqual(c.getState().task.compactionReceipts.map(r=>r.status),['compacted','noop','rejected','unknown']);
  assert.equal(c.getState().task.contextCompactions.at(-1).summarizedThrough,'opaque/cursor');
 }finally{await c.close();}
}
