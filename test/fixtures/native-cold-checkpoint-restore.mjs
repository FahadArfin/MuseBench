// A real original restore creates the Before restore checkpoint that Rust will later restore.
import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {mkdir,readFile,realpath,unlink,writeFile} from 'node:fs/promises';
import {join,relative,isAbsolute,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createSourceSnapshots} from '../../src/controller/source-snapshots.mjs';
const [action,dataDir,projectsDir,taskId,backupId]=process.argv.slice(2);
const base=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const components=relative(base,await realpath(dataDir)).split(sep);
assert.match(components[0],/^a2-[a-f0-9]{32}$/);assert.equal(components.at(-1),'source-data');
const sub=relative(join(base,components[0]),await realpath(projectsDir));assert.ok(sub&&!sub.startsWith('..')&&!isAbsolute(sub));
const filename=join(dataDir,'musebench.sqlite'),memo=join(dataDir,'fixture-checkpoint-review.json');
const options={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0};
const selected=db=>JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
const sha=b=>createHash('sha256').update(b).digest('hex');
const db=new DatabaseSync(filename);const a=selected(db);assert.equal(a.task.id,taskId);
const folder=a.activeProject.root;const child=relative(projectsDir,folder);assert.ok(child&&!child.startsWith('..')&&!isAbsolute(child));db.close();
const store=createSourceSnapshots({directory:join(dataDir,'source-objects')});
try{
 if(action==='seed'){
  await mkdir(join(folder,'nested'),{recursive:true});
  for(const [p,body] of Object.entries({'anchor.txt':'original marker\n','replace.txt':'original version\n','nested/create.txt':'originally present\n','sibling.txt':'untouched sibling\n'})){await writeFile(join(folder,p),body,{flag:'wx'});}
  await writeFile(join(folder,'anchor.txt'),'temporary bootstrap marker\n');
  const bootstrap=await store.snapshot(folder,{verify:true});const id=randomUUID();
  const conn=new DatabaseSync(filename);
  const item={id,taskId,title:'Original bootstrap checkpoint',createdAt:new Date().toISOString(),revision:bootstrap.revision,files:bootstrap.files};
  conn.prepare('INSERT INTO checkpoints VALUES(?,?,?,?)').run(id,taskId,item.revision,JSON.stringify(item));conn.close();
  await writeFile(join(folder,'anchor.txt'),'original marker\n');
  const c=await createController(options);let snapshot;
  try{
   const inspect=await c.inspectCheckpoint({taskId,id});
   assert.ok(inspect.files.some(f=>f.path==='anchor.txt'&&f.restorable));
   const state=await c.dispatch({type:'restoreCheckpoint',taskId,id,revision:inspect.revision,paths:['anchor.txt']});assert.equal(state.error,null);
   snapshot=state.checkpoints.find(r=>r.title.startsWith('Before restore'));assert.ok(snapshot?.id);
  }finally{await c.close();}
  await writeFile(join(folder,'anchor.txt'),'original marker\n');
  await writeFile(join(folder,'replace.txt'),'current changed version\n');
  await unlink(join(folder,'nested/create.txt'));
  await writeFile(join(folder,'delete.txt'),'created since checkpoint\n',{flag:'wx'});
  const current=await store.snapshot(folder,{verify:true});
  await writeFile(memo,JSON.stringify({checkpoint:snapshot.id,current:current.revision,checkpointRevision:snapshot.revision}));
  console.log(JSON.stringify({checkpoint:snapshot.id,revision:current.revision,folder}));
 }else if(action==='verify'){
  const expected=JSON.parse(await readFile(memo,'utf8'));
  const session=new DatabaseSync(filename,{readOnly:true});let op;
  try{
   const latest=selected(session),task=JSON.parse(session.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
   assert.deepEqual(latest.task,task);assert.equal(task.revision,expected.checkpointRevision);
   assert.equal(task.check,null);assert.deepEqual(task.checkReceipts,[]);assert.equal(task.acceptedRevision,null);assert.equal(task.previewRevision,null);
   const message=task.messages.at(-1);assert.equal(message.role,'system');assert.match(message.text,/Selected files restored/);
   const backup=JSON.parse(session.prepare('SELECT json FROM checkpoints WHERE task_id=? AND id=?').get(taskId,backupId).json);
   assert.ok(backup.title.startsWith('Before restore'));assert.equal(backup.revision,expected.current);assert.equal(latest.checkpoints[0].id,backup.id);
   assert.equal(backup.files['replace.txt'].hash,sha('current changed version\n'));assert.equal(backup.files['nested/create.txt'],undefined);
   op=JSON.parse(session.prepare('SELECT json FROM restore_operations WHERE task_id=? ORDER BY rowid DESC LIMIT 1').get(taskId).json);
   assert.equal(op.status,'completed');assert.deepEqual(op.paths,op.completed);assert.equal(op.pending,undefined);
   assert.deepEqual([...op.paths].sort(),['delete.txt','nested/create.txt','replace.txt']);
   for(const snapshot of [op.before,op.after,backup.files])for (const file of Object.values(snapshot))if(file.object)await store.verify(file);
  }finally{session.close();}
  assert.equal(await readFile(join(folder,'replace.txt'),'utf8'),'original version\n');
  assert.equal(await readFile(join(folder,'nested/create.txt'),'utf8'),'originally present\n');
  await assert.rejects(readFile(join(folder,'delete.txt')),{code:'ENOENT'});
  assert.equal(await readFile(join(folder,'sibling.txt'),'utf8'),'untouched sibling\n');
  const c=await createController(options);try{
    const view=await c.inspectCheckpoint({taskId,id:expected.checkpoint});assert.deepEqual(view.files,[]);
    const redo=await c.inspectCheckpoint({taskId,id:backupId});
    assert.deepEqual(redo.files.map(f=>f.path).sort(),['delete.txt','nested/create.txt','replace.txt']);
    assert.ok(redo.files.every(f=>f.restorable));
    assert.ok(view.operations.some(o=>o.id===op.id&&o.status==='completed'&&o.completed===3&&o.total===3));
  }finally{await c.close();}
  console.log(JSON.stringify({verified:true,operation:op.id,count:op.completed.length}));
 }else if(action==='verify-pending'){
  const session=new DatabaseSync(filename,{readOnly:true});
  try{
   const row=JSON.parse(session.prepare('SELECT json FROM restore_operations WHERE task_id=? ORDER BY rowid DESC LIMIT 1').get(taskId).json);
   assert.equal(row.status,'applying');assert.equal(row.pending,'replace.txt');assert.deepEqual(row.completed,[]);
   assert.equal(await readFile(join(folder,'replace.txt'),'utf8'),'current changed version\n');
   await assert.rejects(readFile(join(folder,'delete.txt')),{code:'ENOENT'});
   assert.equal(await readFile(join(folder,'sibling.txt'),'utf8'),'untouched sibling\n');
   process.stdout.write(JSON.stringify({pending:row.pending}));
  }finally{session.close();}
 }else throw Error('Unknown disposable checkpoint action');
}finally{await store.close();}
