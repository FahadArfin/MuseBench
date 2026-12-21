import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createFilePreview} from '../../electron/file-preview.mjs';

const [action,dataDir,projectsDir,projectId,taskId,before]=process.argv.slice(2);
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const draftKey=projectId+':'+taskId;
function protectedRows(){
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
  try {
    const tables=['tasks','chat_history','execution_receipts'];
    const rows=tables.map(name=>db.prepare('SELECT * FROM '+name+' ORDER BY rowid').all());
    rows.push(db.prepare('SELECT * FROM code_drafts WHERE draft_key<>? ORDER BY rowid').all(draftKey));
    return hash(JSON.stringify(rows));
  }finally{db.close();}
}
// Controller startup/shutdown may refresh its own task rows. Compare the two closed database states.
if(action==='verify')assert.equal(protectedRows(),before);
let receipt;
const app=await createController(options);
try{
  let state=app.getState();
  assert.equal(state.task.id,taskId);
  assert.equal(state.activeProject.id,projectId);
  const file={path:'note.md',hash:hash(await readFile(join(state.activeProject.root,'note.md')))};
  const owner={projectId,taskId};
  const prefix='Retain unsent text';
  if(action==='seed'){
    await app.saveCodeDraft({...owner,text:prefix,mode:'plan',files:[file],images:[],annotations:[]});
    state=app.getState();
  }
  const preview=createFilePreview({getState:()=>state});
  const comments=[{page:1,x:0.5,y:0.00001,quote:'project CSS',note:' \tA local note \u{1f319}\nsecond line  '}];
  const {token,revision}=await preview.open({taskId,path:'Reports/preview.html'});
  const {text}=await preview.feedback({taskId,token,comments});
  await preview.close();
  const draft=state.drafts[draftKey];
  assert.deepEqual(draft.files,[file]);assert.equal(draft.mode,'plan');
  if(action==='seed'){
    assert.equal(draft.text,prefix);
    receipt={revision};
  }else{
    assert.equal(action,'verify');assert.equal(draft.text,prefix+'\n\n'+text);
  }
}finally{await app.close();}
if(receipt)console.log(JSON.stringify({...receipt,protectedHash:protectedRows()}));
