import assert from 'node:assert/strict';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {newGoalDriver} from '../../src/shared/goal-driver.mjs';

const [action,dataDir,projectsDir,id]=process.argv.slice(2);
const dbPath=join(dataDir,'musebench.sqlite');
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
if(action==='original'){
  const c=await createController(options);
  try{
    const set=await c.dispatch({type:'setGoal',objective:'  Original intent  ',status:'active'});
    assert.equal(set.task.id,id);assert.deepEqual(set.task.goal,{objective:'Original intent',status:'active',driver:{armed:false}});
    const paused=await c.dispatch({type:'pauseGoalContinuation'});
    assert.equal(paused.task.goal.driver.reason,'Paused by you');
  }finally{await c.close();}
  const db=new DatabaseSync(dbPath);try{
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    const persistedDriver=newGoalDriver({maxRounds:3,minutes:5,now:Date.parse(task.updatedAt)});
    task.goal.driver=persistedDriver;task.goal.note='Retained setting';
    db.exec('BEGIN IMMEDIATE');
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),id);
    db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(task));
    db.exec('COMMIT');
    console.log(JSON.stringify({goal:task.goal,updatedAt:task.updatedAt}));
  }finally{db.close();}
}else if(action==='verify'){
  const db=new DatabaseSync(dbPath,{readOnly:true});try{
    const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(app.task,t);assert.equal(app.tasks.find(r=>r.id===id).updatedAt,t.updatedAt);
    assert.equal(db.prepare('select title from analytics_chats where task_id=?').get(id).title,t.title);
    assert.equal(db.prepare('select count(*) as n from execution_receipts where task_id=?').get(id).n,0);
    assert.equal(t.goal.objective,'Review the saved work Ω.');assert.equal(t.goal.status,'paused');assert.equal(t.goal.note,'Retained setting');
    assert.equal(t.goal.driver.armed,false);assert.equal(t.goal.driver.reason,'Goal edited');assert.equal(t.goal.driver.maxRounds,3);
  }finally{db.close();}
  const c=await createController(options);
  try{
    const t=c.getState().task;assert.equal(t.id,id);assert.equal(t.goal.note,'Retained setting');assert.equal(t.goal.objective,'Review the saved work Ω.');
    assert.equal(t.goal.driver.armed,false);assert.equal(t.goal.driver.reason,'Restarted; explicitly start a new bounded continuation');
  }finally{await c.close();}
}else throw Error('Unknown goal fixture action.');
