import assert from 'node:assert/strict';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {ordinarySidebarState} from '../../src/controller/ordinary-sidebar.mjs';
const [action,dataDir,projectsDir,project,last,other,sizeArg]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
if(action==='reopen'){
  const controller=await createController(options);
  try {const state=controller.getState();assert.equal(state.activeProject.id,project);assert.equal(state.task.id,other);}
  finally {await controller.close();}
}else{
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try{
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    const key='project:'+project;
    if(action==='seed'){
      const size=Number(sizeArg);const saved=app.tasks.filter(row=>row.projectId===project);
      assert.equal(saved.length,2);assert.equal(app.task.id,last);
      const template=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(last).json);
      const before=app.tasks.find(row=>row.id===last);
      const insert=db.prepare('INSERT INTO tasks(id,json) VALUES(?,?)');
      const rows=[];
      db.exec('BEGIN IMMEDIATE');
      for(let i=0;i<size-2+1;i++){
        const id='retained-sidebar-'+String(i).padStart(4,'0');
        const archived=i===size-2;
        const stamp=new Date(Date.UTC(2021,1,1)+i*1000).toISOString();
        const fields={id,title:'Saved 月 '+i,createdAt:stamp,updatedAt:stamp,archived};
        insert.run(id,JSON.stringify({...template,...fields}));
        rows.push({...before,...fields});
      }
      app.tasks=[...app.tasks,...rows];
      const order=rows.filter(row=>!row.archived).map(row=>row.id);
      order.splice(Math.floor(size/2),0,other);order.push(last);
      app.sidebarOrder={...app.sidebarOrder,[key]:order};
      db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');
      const expected=ordinarySidebarState(app).tasks.filter(row=>row.projectId===project&&!row.archived).map(row=>row.id);
      assert.equal(expected.length,size);process.stdout.write(JSON.stringify(expected));
    }else if(action==='reorder'){
      app.sidebarOrder[key].reverse();
      db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
    }else throw Error('Unknown sidebar fixture operation');
  }finally{db.close();}
}
