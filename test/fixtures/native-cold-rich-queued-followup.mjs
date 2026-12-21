// Original stores and context composer, used only on a disposable profile.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createDraftStore} from '../../src/controller/code-drafts.mjs';
import {composeChatContext} from '../../src/shared/chat-context.mjs';

const [phase, dataDir, , taskId, promptId, variant='typed'] = process.argv.slice(2);
const db = new DatabaseSync(join(dataDir,'musebench.sqlite'), {readOnly:phase!=='seed'});
try {
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(app.task,task);
  const key = `${task.projectId}:${taskId}`;
  if (phase === 'seed') {
    const drafts = createDraftStore(db);
    const draft = drafts.read()[key];
    assert.equal(draft.images.length,1);
    assert.equal(draft.annotations.length,1);
    if (variant==='annotations') draft.text='  \n';
    else if (variant==='image-only') {draft.text='  \n';draft.annotations=[];}
    else if (variant==='whitespace') draft.text='  Review the saved project note Ω.  ';
    else assert.equal(variant,'typed');
    const text = await readFile(join(app.activeProject.root,'note.md'),'utf8');
    const hash = createHash('sha256').update(text).digest('hex');
    draft.files = [{path:'note.md',hash}];
    const attachments = [{path:'note.md',hash,text}];
    const submission=draft.text.trim()||(draft.annotations.length?'Please address the attached page annotations.':'Please address the feedback on the annotated images.');
    const prompt = composeChatContext({task,project:app.activeProject,memories:app.memories,text:submission,
      files:draft.files,images:draft.images,annotations:draft.annotations,attachments,history:false,nativeSession:true}).prompt;
    db.exec('BEGIN IMMEDIATE');
    drafts.write(key,draft);
    app.drafts[key]=draft;
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
    db.exec('COMMIT');
    const imageDir=createHash('sha256').update(task.projectId).digest('hex');
    const sourcePath=join(dataDir,'code-images',imageDir,`${draft.images[0].annotation.source.id}.png`);
    console.log(JSON.stringify({prompt,raw:draft.text,submission,files:draft.files,images:draft.images,annotations:draft.annotations,sourcePath}));
  } else {
    const queued=task.promptQueue[0];
    const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(promptId,taskId).json);
    const user=task.messages.find(m=>m.id===promptId);
    assert.ok(user);
    assert.equal(user.text,variant==='annotations'?'Please address the attached page annotations.':variant==='image-only'?'Please address the feedback on the annotated images.':'Review the saved project note Ω.');
    assert.equal(user.files.length,1);
    assert.equal(user.images.length,1);
    assert.equal(user.annotations.length,variant==='image-only'?0:1);
    assert.equal(user.files[0].path,'note.md');
    assert.equal(user.sources[0].path,'note.md');
    assert.equal(createHash('sha256').update(user.sources[0].text).digest('hex'),user.files[0].hash);
    assert.equal(user.images[0].annotation.marks[0].text,'Keep the marker visible Ω.');
    if(variant!=='image-only')assert.equal(user.annotations[0].note,'Increase the contrast Ω.');
    const linked=db.prepare('SELECT image_id FROM history_images WHERE task_id=? AND message_id=? ORDER BY image_id').all(taskId,promptId);
    assert.deepEqual(linked.map(v=>v.image_id),[user.images[0].id,user.images[0].annotation.source.id].sort());
    assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key),undefined);
    if (phase==='accepted') {assert.equal(task.promptQueue.length,0);assert.equal(receipt.acceptance,'accepted');assert.equal(receipt.result,'completed');}
    else if (phase==='unknown') {assert.equal(queued.delivery,'unknown');assert.deepEqual(queued.images,user.images);assert.deepEqual(queued.annotations,user.annotations);assert.deepEqual(queued.files,user.files);assert.equal(receipt.result,'unknown');}
    else throw Error('Unknown phase');
    console.log(JSON.stringify({phase}));
  }
} finally {db.close();}
