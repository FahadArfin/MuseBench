import assert from 'node:assert/strict';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {validateRunOptions} from '../../src/shared/run-options.mjs';

const [step,dataDir,projectsDir,id]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const dbPath=join(dataDir,'musebench.sqlite');
const old={model:'saved:model-v1',reasoning:'high',approval:'ask'};
const final={model:old.model,reasoning:'xhigh',approval:'auto',budget:'deep'};
if(step==='original'){
  const db=new DatabaseSync(dbPath);
  try{
    db.exec('BEGIN IMMEDIATE');
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.equal(app.task.id,id);
    task.runOptions=validateRunOptions(old);
    task.promptQueue=[{id:'retained-queue-item',text:'A previously reviewed prompt',mode:'chat',createdAt:task.updatedAt,revision:1,runOptions:{...old,reasoning:'low'}}];
    task.queuePaused=true;
    task.queueHold=true;
    app.task=task;
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),id);
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
    db.exec('COMMIT');
  }finally{db.close();}
}else if(step==='verify'){
  const db=new DatabaseSync(dbPath,{readOnly:true});
  try{
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(task.runOptions,final);
    assert.deepEqual(app.task,task);
    assert.equal(app.tasks.find(row=>row.id===id).updatedAt,task.updatedAt);
    assert.deepEqual(task.promptQueue[0].runOptions,{...old,reasoning:'low'});
    assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts').get().n,0);
  }finally{db.close();}
  const controller=await createController(options);
  try{
    assert.deepEqual(controller.getState().task.runOptions,final);
    const original=await controller.dispatch({type:'setRunOptions',runOptions:{reasoning:'medium',approval:'ask'}});
    assert.equal(original.error,null);
    assert.deepEqual(original.task.runOptions,{...final,reasoning:'medium',approval:'ask'});
  }finally{await controller.close();}
}else throw Error('Unsupported fixture operation');
