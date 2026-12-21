import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createExecutionLedger} from '../../src/controller/execution-ledger.mjs';
import {createRunNotifier} from '../../electron/notifications.mjs';
const [action,dataDir,projectsDir]=process.argv.slice(2),dbPath=join(dataDir,'musebench.sqlite');
if(action==='seed'){
  const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
  let state;
  try {const dir=join(projectsDir,'Notifications');await mkdir(dir);await c.dispatch({type:'openProject',path:dir});state=await c.dispatch({type:'newTask',mode:'manual',request:'PRIVATE body'});assert.equal(state.error,null);}finally{await c.close();}
  const task=state.task.id,project=state.activeProject.id,run='fixture-approved-run';
  const db=new DatabaseSync(dbPath);
  try {
    const event={id:run,promptId:run,status:'queued',prompt:'PRIVATE notification content'};
    db.prepare("UPDATE tasks SET json=json_set(json,'$.runs',json(?)) WHERE id=?").run(JSON.stringify([event]),task);
    db.prepare("UPDATE app SET json=json_set(json,'$.task.runs',json(?)) WHERE id=1").run(JSON.stringify([event]));
    const ledger=createExecutionLedger(db);ledger.begin(task,{id:run,executionId:run});ledger.patch(run,{phase:'settled',result:'completed'});
  }finally{db.close();}
  const events=[];let focused=false;const notifier=createRunNotifier({isFocused:()=>focused,report:(id,s)=>events.push(['delivery',id,s]),send:(options,r)=>{events.push(['notice',options.title,options.body,options.silent,r.taskId]);r.delivery('shown');}});
  notifier.configure({completion:true,attention:true,sound:false});
  const observe=(status,input=false)=>notifier.observe({task:{id:task,runs:[{id:run,status,prompt:'PRIVATE notification content'}]},runtime:input?{pending:{kind:'input',questions:['PRIVATE']}}:{}});
  observe('queued');observe('working');observe('waiting',true);observe('waiting',true);observe('working');focused=true;observe('completed');focused=false;observe('working');observe('failed');observe('failed');
  process.stdout.write(JSON.stringify({task,project,run,events}));
}else if(action==='complete'){
  const db=new DatabaseSync(dbPath);
  try{db.exec("UPDATE tasks SET json=json_set(json,'$.runs[0].status','completed') WHERE json_extract(json,'$.runs[0].id')='fixture-approved-run'; UPDATE app SET json=json_set(json,'$.task.runs[0].status','completed') WHERE id=1");}finally{db.close();}
}else if(action==='verify'){
  const db=new DatabaseSync(dbPath);
  try {const [row]=db.prepare("SELECT json FROM execution_receipts WHERE id='fixture-approved-run'").all();
    const receipt=JSON.parse(row.json);assert.equal(receipt.delivery,'shown');assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'completed');
    assert.equal(createExecutionLedger(db).list(receipt.taskId)[0].delivery,'shown');}finally{db.close();}
}else throw Error('Unknown notice fixture');
