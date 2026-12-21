import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {profileStats} from '../../src/shared/profile-stats.mjs';

const [dataDir,projectsDir]=process.argv.slice(2);
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
try{
  const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const p=app.projects[0],size=135-app.projects.length;
  const addProject=db.prepare('INSERT INTO projects(id,json) VALUES(?,?)');
  const template=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(app.tasks[0].id).json);
  const addTask=db.prepare('INSERT INTO tasks(id,json) VALUES(?,?)');
  db.exec('BEGIN IMMEDIATE');
  for(let i=0;i<size;i++){
    const id='saved-profile-project-'+i,name='Activity 月 '+i,root=join(projectsDir,id);
    await mkdir(root);const saved={...p,id,name,root};app.projects.push(saved);addProject.run(id,JSON.stringify(saved));
    if(i===size-1){
      for(let n=0;n<9;n++){
        const fields={id:'extra-profile-chat-'+n,projectId:id,title:'Saved journal '+n,createdAt:new Date(2026,2,8+n,12).toISOString(),pinned:n===0,archived:n===1};
        const row={...template,...fields};addTask.run(row.id,JSON.stringify(row));app.tasks.push({...app.tasks[0],...fields});
      }
    }
  }
  db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');
}finally{db.close();}
const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
try{
  const {tasks,projects}=c.getState();assert.equal(tasks.length,15);assert.equal(projects.length,135);
  const now=new Date(2026,2,10,12);
  const ranked=projects.map(p=>({id:p.id,name:p.name,chats:tasks.filter(t=>t.projectId===p.id).length})).sort((a,b)=>b.chats-a.chats).slice(0,6);
  assert.equal(ranked[0].chats,9);
  console.log(JSON.stringify({now:now.toISOString(),projectCount:projects.length,ranked,stats:profileStats(tasks,now),pinned:tasks.filter(t=>t.pinned&&!t.archived).length,archived:tasks.filter(t=>t.archived).length}));
}finally{await c.close();}
