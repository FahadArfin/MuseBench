import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createActivityInbox} from '../../src/controller/activity-inbox.mjs';
import {createBackgroundEngine} from '../../electron/background-engine.mjs';
import {traySections} from '../../electron/notification-tray.mjs';
const [action,dataDir,projectsDir]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
let quit=0,open=true;
const bg=await createBackgroundEngine({dataDir,createTray:()=>({destroy(){}}),openWindow:()=>{open=true;},windowOpen:()=>open,quit:()=>{quit++;},isBusy:()=>false});
try{
 if(action==='seed'){
   const c=await createController(options);
   let task,project,state;
   try {
     for(const name of ['Earlier','Current & open']){
       const path=join(projectsDir,name);await mkdir(path);
       await c.dispatch({type:'openProject',path});
       state=await c.dispatch({type:'newTask',request:name,mode:'manual'});assert.equal(state.error,null);
     }
     project=state.activeProject.id;task=state.task.id;
   }finally{await c.close();}
   const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
   try{createActivityInbox(db).record(task,{source:'run',sourceId:'one',kind:'run_completed'});}finally{db.close();}
   const oracle=await createController(options);
   try{const after=oracle.getState();process.stdout.write(JSON.stringify({project,task,menu:traySections(after)}));}finally{await oracle.close();}
   assert.equal(bg.snapshot().enabled,false);
   await bg.command({type:'set',enabled:true});
   open=false;bg.windowClosed();assert.equal(quit,0);
 }else if(action==='verify'){
   assert.equal(bg.snapshot().enabled,false);
   open=false;bg.windowClosed();assert.equal(quit,1);
   const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
   try{const inbox=createActivityInbox(db).list();assert.equal(inbox.length,1);assert.ok(inbox[0].readAt);}finally{db.close();}
 }else throw Error('Unknown tray fixture');
}finally{await bg.close();}
