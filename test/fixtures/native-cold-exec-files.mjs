import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
const [op,dataDir,projectsDir,taskId,mode,receiptId]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const saved=join(dataDir,'captured-files-'+mode+'.json');
const text='Review this local note Ω. '+mode;
if(op==='seed'){
 const c=await createController(options);
 try {
  const p=c.getState().activeProject;
  // Selection order differs from the original UTF-16 order in the prompt.
  const sourceRows=[['z-notes.md',mode+' saved source 月\nsecond line 🪴'],['A-notes.md','shared original content Ω.']];
  const refs=[];
  for(const [path,body] of sourceRows){
   await writeFile(join(p.root,path),body);
   refs.push({path,hash:createHash('sha256').update(body).digest('hex')});
  }
  await c.saveCodeDraft({projectId:p.id,taskId,text,mode,files:refs,images:[],annotations:[]});
  const before=await c.inspectContext({projectId:p.id,taskId,text,files:refs,images:[],annotations:[]});
  assert.deepEqual(before.attachments.map(r=>r.path),['z-notes.md','A-notes.md']);
  assert.deepEqual(before.receipt.sources.map(r=>r.path),['A-notes.md','z-notes.md']);
  if(mode==='plan'){assert.equal(before.replayedFiles,2);assert.ok(before.prompt.includes('chat saved source 月'));}
  const {prompt,files,attachments,...summary}=before;
  await writeFile(saved,JSON.stringify({summary,refs,attachments}));
  console.log(JSON.stringify({prompt,refs,root:p.root}));
 }finally{await c.close();}
}else if(op==='verify'){
 const expected=JSON.parse(await readFile(saved,'utf8'));
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 try {
  const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const row=task.messages.find(r=>r.id===receiptId);
  assert.deepEqual(row.files,expected.refs);assert.deepEqual(row.sources,expected.attachments);
  const metadata=JSON.parse(db.prepare('SELECT metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,receiptId).metadata);
  assert.equal(metadata.id,receiptId);assert.equal(metadata.role,'user');
  // The original history index stores text and annotation metadata. Snapshots belong to task.messages.
  assert.equal(metadata.files,undefined);assert.equal(metadata.sources,undefined);
  assert.deepEqual(task.contextSummary,expected.summary);
 }finally{db.close();}
 const c=await createController(options);
 try{const t=c.getState().task,m=t.messages.find(r=>r.id===receiptId);assert.deepEqual(m.files,expected.refs);assert.deepEqual(m.sources,expected.attachments);}
 finally{await c.close();}
} else throw Error('Unrecognized attachment fixture.');
