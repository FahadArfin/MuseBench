import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {sidebarSort} from '../../src/shared/sidebar-order.mjs';
const [op,dataDir,projectsDir,source,other,task,sizeArg]=process.argv.slice(2);
if(op==='reopen'){
  const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
  try{const s=c.getState();assert.equal(s.activeProject.id,other);assert.equal(s.task.id,task);assert.ok(s.projects.length>=1000);}
  finally {await c.close();}
}else{
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try{
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    if(op==='seed'){
      const sample=app.projects.find(p=>p.id===source);
      const insert=db.prepare('INSERT INTO projects(id,json) VALUES(?,?)');
      const size=sizeArg===undefined?1000:Number(sizeArg);
      assert.ok(Number.isSafeInteger(size) && size>=102 && size<=1000);
      const missing=size-app.projects.length;
      const template=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(task).json);
      const summary=app.tasks.find(t=>t.id===task);
      const putTask=db.prepare('INSERT INTO tasks(id,json) VALUES(?,?)');
      const coverage=db.prepare("INSERT INTO history_coverage(task_id,coverage) VALUES(?,'app-received')");
      db.exec('BEGIN IMMEDIATE');
      for(let i=0;i<missing;i++){
        const id='saved-project-'+String(i).padStart(4,'0'),root=join(projectsDir,id);
        await mkdir(root);
        const row={...sample,id,root,name:'Saved project '+i};app.projects.push(row);insert.run(id,JSON.stringify(row));
        if(i<111){
          const chat='folder-chat-'+i,fields={id:chat,projectId:id,title:'Project journal '+i};
          putTask.run(chat,JSON.stringify({...template,...fields,messages:[]}));coverage.run(chat);app.tasks.push({...summary,...fields});
        }
      }
      const order=app.projects.map(p=>p.id).filter(id=>id!==source&&id!==other).reverse();
      order.splice(541,0,other);order.push(source);
      app.sidebarOrder={...app.sidebarOrder,projects:order};
      db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');
      process.stdout.write(JSON.stringify(sidebarSort(app.projects,order).map(v=>v.id)));
    }else if(op==='missing-folder'||op==='restore-folder'){
      const id='saved-project-0110',record=app.projects.find(p=>p.id===id);
      const path=join(projectsDir,op==='missing-folder'?'saved-project-that-no-longer-exists':id);
      db.exec('BEGIN IMMEDIATE');
      record.root=path;
      db.prepare("UPDATE projects SET json=json_set(json,'$.root',?) WHERE id=?").run(path,id);
      db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');
    }else if(op==='clear-order'){
      app.sidebarOrder.projects=[];db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
    }else throw Error('Unknown original-project fixture action');
  }finally{db.close();}
}
