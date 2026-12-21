import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {createDictationRecovery,DICTATION_RECOVERY_KEY as key} from '../../src/shared/dictation-recovery.mjs';
import {appendDictation} from '../../src/shared/dictation-budget.mjs';
import {createController} from '../../src/controller/index.mjs';

const [action,dataDir,projectsDir,projectId,taskId] = process.argv.slice(2);
const native = 'native-dictation:'+createHash('sha256').update(JSON.stringify({domain:'code-draft',target:{projectId,taskId}})).digest('hex');
const target = projectId+':'+taskId;
const settings = path.join(dataDir,'settings-local-storage.json');
const slot = path.join(dataDir,'dictation-recovery-v1.json');
const other = 'other-project:other-chat';
function original(raw) {
  const saved=new Map(raw?[[key,raw]]:[]);
  const storage={getItem:k=>saved.get(k)??null,setItem:(k,v)=>saved.set(k,v),removeItem:k=>saved.delete(k)};
  const owner=createDictationRecovery({storage:()=>storage,legacyStorage:()=>({getItem:()=>null,removeItem(){}})});
  owner.load(); assert.equal(owner.error(),'');
  return {owner,read:()=>saved.get(key)};
}
if(action==='seed'){
  const renderer=original(), worker=original();
  renderer.owner.retain(target,'A🧭 final'); renderer.owner.retain(other,'Other renderer chat');
  worker.owner.retain(native,'Saved native speech'); worker.owner.retain(other,'Other native chat');
  renderer.owner.flush();worker.owner.flush();
  await writeFile(settings,JSON.stringify({[key]:renderer.read(),'existing.preference':'retain me'}),{flag:'wx'});
  await writeFile(slot,worker.read(),{flag:'wx'});
}else if(action==='race'){
  const outer=JSON.parse(await readFile(settings,'utf8'));
  const renderer=original(outer[key]);renderer.owner.retain(other,'changed elsewhere');renderer.owner.flush();
  outer[key]=renderer.read();await writeFile(settings,JSON.stringify(outer));
}else if(action==='verify'){
  const outer=JSON.parse(await readFile(settings,'utf8')), renderer=original(outer[key]);
  const worker=original(await readFile(slot,'utf8'));
  assert.equal(outer['existing.preference'],'retain me');
  assert.equal(renderer.owner.text(target),'🧭 final');
  assert.equal(renderer.owner.text(other),'Other renderer chat changed elsewhere');
  assert.equal(worker.owner.text(native),'');
  assert.equal(worker.owner.text(other),'Other native chat');
  const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
  try{
    const draft=controller.getState().drafts[target];
    const expected=appendDictation('x'.repeat(15997),'A🧭 final');
    assert.equal(draft.text,expected.text);
    assert.equal(renderer.owner.text(target),expected.remainder);
    assert.equal(draft.mode,'plan');assert.equal(draft.files[0].path,'note.txt');
  }finally{await controller.close();}
}else throw Error('Unknown fixture action.');
