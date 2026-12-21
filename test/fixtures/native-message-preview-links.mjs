import assert from 'node:assert/strict';
import {link,mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createHistoryStore} from '../../src/controller/chat-history.mjs';
import {linkedPreviewFiles} from '../../src/shared/file-preview.mjs';

const [op,dataDir,projectsDir,taskId,messageId]=process.argv.slice(2);
if(op==='revise-snapshot'){
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try {
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
    const row=task.messages.find(m=>m.id===messageId);assert.ok(row);
    row.text='New saved body without the old document link.';
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.equal(app.task.id,task.id);app.task=task;
    db.exec('BEGIN IMMEDIATE');
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),taskId);
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');
  }finally{db.close();}
}else if(op==='revise'){
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  try {createHistoryStore(db).put(taskId,{id:messageId,at:'2026-12-01T18:00:00.000Z',role:'user',text:'Replaced source record'});}
  finally {db.close();}
}else{
  assert.equal(op,'seed');
  const root=join(projectsDir,'Linked project');
  const nested=join(root,'Reports');
  await mkdir(nested,{recursive:true});
  const journal='# Retained journal 月\n\nLinked content from this project.\n';
  await writeFile(join(nested,'Journal 月.md'),journal);
  await writeFile(join(root,'Ledger.txt'),'First line\n');
  const outside=join(projectsDir,'Other folder');await mkdir(outside);
  await writeFile(join(outside,'other.md'),'Other project');
  await link(join(outside,'other.md'),join(root,'cross.md'));
  const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
  try{
    await c.dispatch({type:'openProject',path:root});
    const earlier=await c.dispatch({type:'newTask',mode:'manual',request:'Earlier conversation'});
    const state=await c.dispatch({type:'newTask',mode:'manual',request:'Links to the project'});
    const body=['[Journal](<Reports/Journal%20%E6%9C%88.md#notes>)','[Duplicate](./Reports/Journal 月.md)',
      '[Ledger]('+pathToFileURL(join(root,'Ledger.txt')).href+'?part=1)','[Other](cross.md)',
      '[Remote](https://example.invalid/no.pdf)','[Parent](%2e%2e/outside.md)','[Host](file://server/share/private.pdf)',
      '[Hidden](.private/no.md)','`[Inline](inline.md)`','```\n[Fenced](fenced.md)\n```',
      ...Array.from({length:25},(_,i)=>'['+(i<2?'Read more':'Additional '+i)+'](extra-'+i+'.md)')].join('\n');
    const expected=linkedPreviewFiles(body,root);assert.equal(expected.length,20);
    assert.deepEqual(expected.slice(0,4),['Reports/Journal 月.md','Ledger.txt','cross.md','extra-0.md']);
    const sent=await c.dispatch({type:'sendMessage',text:body});assert.equal(sent.error,null);
    const m=sent.task.messages.find(row=>row.text===body);assert.ok(m);
    console.log(JSON.stringify({project:state.activeProject.id,task:state.task.id,parked:earlier.task.id,message:m.id,expected,journal}));
  }finally{await c.close();}
}
