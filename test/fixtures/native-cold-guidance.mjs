import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const [action,dataDir,projectsDir]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const projectText='Native instructions · 月';
const memories='Use local fixtures Ω.';
const readDb=()=>new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
function rows(db) {
  const snapshot={};
  for(const {name} of db.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").all()){
    assert.match(name,/^[a-zA-Z0-9_]+$/);
    snapshot[name]=db.prepare('SELECT * FROM "'+name+'" ORDER BY rowid').all().map(row=>Object.fromEntries(
      Object.entries(row).map(([k,v])=>[k,k==='json'&&typeof v==='string'?JSON.parse(v):v])
    ));
  }
  return snapshot;
}
function expected(base,projectId,projectValue,memoriesValue) {
  const result=structuredClone(base);
  const app=result.app[0].json;
  if(projectValue!==undefined){
    const source=result.projects.filter(r=>r.id===projectId);
    const listed=app.projects.filter(r=>r.id===projectId);
    assert.equal(source.length,1);assert.equal(listed.length,1);assert.equal(app.activeProject.id,projectId);
    for(const entry of [source[0].json,app.activeProject,listed[0]])entry.instructions=projectValue;
  }
  if(memoriesValue!==undefined)app.memories=memoriesValue;
  app.error=null;
  return result;
}
if(action==='seed-empty'||action==='read-empty'){
  const c=await createController(options);
  try {
    const state=action==='seed-empty'?await c.dispatch({type:'setMemories',text:'Original empty workspace memory'}):c.getState();
    assert.equal(state.error,null);
    assert.equal(state.activeProject,null);
    assert.equal(state.task,null);
    assert.equal(state.projects.length,0);
    assert.equal(state.memories,action==='seed-empty'?'Original empty workspace memory':'Native empty workspace memory');
  }finally{await c.close();}
}else if(action==='seed'){
  const c=await createController(options);
  for(const label of ['Sibling','Selected']){
    const dir=join(projectsDir,label);await mkdir(dir);
    assert.equal((await c.dispatch({type:'openProject',path:dir})).error,null);
    assert.equal((await c.dispatch({type:'newTask',request:label,mode:'manual'})).error,null);
  }
  const db=readDb(),selected=c.getState();
  try {
    const a=rows(db);
    const orig=await c.dispatch({type:'setProjectInstructions',projectId:selected.activeProject.id,text:'  Original project  '});
    assert.equal(orig.error,null);assert.deepEqual(rows(db),expected(a,selected.activeProject.id,'Original project',undefined));
    const b=rows(db);
    const mem=await c.dispatch({type:'setMemories',text:'  Original memories  '});
    assert.equal(mem.error,null);assert.deepEqual(rows(db),expected(b,selected.activeProject.id,undefined,'Original memories'));
  } finally {db.close();await c.close();}
  console.log(JSON.stringify({project:selected.activeProject.id,task:selected.task.id}));
}else if(action==='snapshot'){
  const db=readDb();try{console.log(JSON.stringify(rows(db)));}finally{db.close();}
}else if(action==='verify'){
  const db=readDb();const baseline=JSON.parse(await (await import('node:fs/promises')).readFile(join(dataDir,'synthetic-guidance-before.json'),'utf8'));
  try{assert.deepEqual(rows(db),expected(baseline,baseline.app[0].json.activeProject.id,projectText,memories));}finally{db.close();}
  const c=await createController(options);
  try {
    const state=c.getState();
    assert.equal(state.activeProject.instructions,projectText);assert.equal(state.memories,memories);
    assert.equal(state.task.id,baseline.app[0].json.task.id);
    assert.equal(state.projects.filter(p=>p.id!==state.activeProject.id).length,1);
  } finally {await c.close();}
}else if(action==='unsupported'){
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try{db.prepare("UPDATE app SET json=json_set(json,'$.memories',json('[1]')) WHERE id=1").run();}finally{db.close();}
}else if(action==='untouched-project'){
  const c=await createController(options);
  try{
    const dir=join(projectsDir,'No chats yet');await mkdir(dir);
    const state=await c.dispatch({type:'openProject',path:dir});
    assert.equal(state.error,null);assert.equal(state.task,null);
    console.log(JSON.stringify({project:state.activeProject.id}));
  }finally{await c.close();}
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try{db.prepare("UPDATE app SET json=json_remove(json,'$.memories') WHERE id=1").run();}finally{db.close();}
}else throw Error('Unknown guidance fixture action.');
