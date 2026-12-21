import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {createController} from '../../src/controller/index.mjs';
import {contextUsagePresentation,restoreContextUsage} from '../../src/shared/native-context-usage.mjs';
import {retainedFixtureRoots,readRetainedCheckpoint} from './native-retained-checkpoint.mjs';

const [phase,inputData,inputProjects,task]=process.argv.slice(2);
const {dataDir,projectsDir,base}=await retainedFixtureRoots(inputData,inputProjects,task);
const expected=JSON.parse(await readFile(join(base,'followup-'+task+'.json'),'utf8'));
const hash=raw=>createHash('sha256').update(raw).digest('hex');
const states={restored:[41,'restored','restored','normal',true,'Context · ≥20.5%'],live:[137,'usage-1','live','warning',true,'Context · ≥68.5%'],
 invalid:[137,'usage-1','live','warning',false,'Context · ≥68.5%'],latest:[169,'usage-3','live','blocked',true,'Context · ≥84.5%'],
 cold:[169,'usage-3','live','blocked',false,'Context · ≥84.5%']};
const [used,cursor,source,pressure,connected,label]=states[phase];
let checked;
function verify(value){
 const reading=restoreContextUsage(value);
 assert.ok(reading);
 assert.deepEqual(value,{...reading,connected});
 assert.deepEqual([reading.sessionId,reading.viewCursor,reading.source,reading.usedTokens,reading.windowTokens,reading.pressure],
   ['owned-parent',cursor,source,used,200,pressure]);
 assert.equal(contextUsagePresentation(reading).label,label);
 assert.ok(Number.isFinite(Date.parse(reading.observedAt)));
 checked=value;
}
await readRetainedCheckpoint(dataDir,base,db=>{
 const original=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(task).json);
 const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 assert.equal(app.activeProject.id,expected.project);assert.deepEqual(app.task,original);
 verify(original.nativeContextUsage);
 const siblings=db.prepare('SELECT id,json FROM tasks WHERE id!=? ORDER BY id').all(task).map(r=>[r.id,hash(r.json)]);
 assert.deepEqual(siblings,expected.siblings);
 const receipts=db.prepare('SELECT json FROM execution_receipts WHERE task_id=? ORDER BY id').all(task).map(r=>JSON.parse(r.json));
 assert.deepEqual(receipts,expected.receipts);
 assert.deepEqual(db.prepare('SELECT message_id FROM chat_history WHERE task_id=? ORDER BY message_id').all(task).map(r=>r.message_id),expected.history);
});
if(phase==='cold'){
 const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
 try{assert.equal(controller.getState().task.id,task);verify(controller.getState().task.nativeContextUsage);}
 finally{await controller.close();}
}
console.log(JSON.stringify(checked));

