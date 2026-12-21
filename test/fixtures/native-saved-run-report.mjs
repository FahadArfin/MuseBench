import assert from 'node:assert/strict';
import {mkdir,writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {createController} from '../../src/controller/index.mjs';
import {createExecEventFold} from '../../src/runtime/exec-events.mjs';
import {combineUsage} from '../../src/shared/native-usage.mjs';

const [dataDir,projectsDir,operation='seed']=process.argv.slice(2);
const run='recorded-original-run',session='recorded-original-session',command='recorded-original-command';
const fold=createExecEventFold();
function event(sequence,type,kind,fields={}){
  fold.accept({schema_version:1,payload_schema_version:1,id:'record-'+sequence,stream:{kind:'session',id:session},sequence,
    record_type:'event',durability:'durable',causation_id:command,recorded_at:sequence,payload_type:type,
    payload:{kind,command_id:command,...(sequence===1?{}:{run_stream:{kind:'run',id:run}}),...fields}});
}
event(1,'runtime.command.accepted','command_accepted',{command_kind:'turn.submit'});
event(2,'session.run.linked','session_run_linked');
event(3,'run.lifecycle.started','run_started');
event(4,'run.model.configured','run_model_configured',{model_id:'original-fixture',provider_id:'meta'});
const receipt={call_id:'confirmed-skill-read',correlation_facts:{tool_name:'read_skill',outcome:'success'},
  text:'<read-skill-result name="docs:guide" status="ok">\n<metadata>\nsource: project\nbytes_returned: 41\nbytes_total: 120\ntruncated: true\n</metadata>\nPrivate skill body Ω\n</read-skill-result>'};
event(5,'tool.result','tool_result',receipt);
event(6,'tool.result','tool_result',{...receipt,call_id:'wrong-approval',correlation_facts:{tool_name:'read_skill',outcome:'failure'}});
event(7,'run.usage','run_usage',{calls:3,completed_calls:2,failed_calls:1,cancelled_calls:0,children_included:true,
  models:[{input_tokens:12345,cached_tokens:100,output_tokens:678,reasoning_tokens:42,calls:3}]});
for(const [i,step] of ['proposed','started','output','completed'].entries()){
  event(8+i,'task.lifecycle.'+step,'task_lifecycle',{task_id:'visible_file_read',task_stream:{kind:'task',id:'visible_file_read'},
    event:{kind:step,task_id:'visible_file_read',tool_name:'read_file',task_kind:'tool.read_file',...(step==='output'?{chunk:'Original public tool output Ω.'}:{})}});
}
const shellOutput='x'.repeat(4095)+'😀\nRecorded shell output Ω.';
for(const [i,sample] of [
  {call:'recorded-command-one',command:'project verification',output:shellOutput,exit_code:-1073741819,
    terminal_status:'failed',terminal_reason:'Recorded process exit',outcome:'failure'},
  {call:'recorded-command-two',command:'saved report',output:'x'.repeat(65535)+'😀',exit_code:0,
    terminal_status:'completed',outcome:'success'}
].entries()){
  event(12+i,'tool.result','tool_result',{call_id:sample.call,correlation_facts:{tool_name:'powershell',outcome:sample.outcome},
    text:JSON.stringify({...sample,truncated:false})});
}
event(14,'run.terminal.completed','run_terminal',{terminal:'completed',text:'Saved report fixture.',reason:null});
const result=fold.finish(0),usage=combineUsage([result.usage,null]),skills=result.skills;
assert.equal(skills.length,1);assert.equal(usage.reportedRuns,1);assert.equal(usage.totalRuns,2);
let active;
function runtime(){
  let state={transport:'exec',status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[],runId:null,fullAccess:false};
  const listeners=new Set();
  const emit=patch=>{state={...state,...patch};for(const fn of listeners)fn(structuredClone(state));};
  return {snapshot:()=>structuredClone(state),subscribe(fn){listeners.add(fn);return()=>listeners.delete(fn);},
    async connect(){emit({status:'idle',transport:'exec',permissionVerified:true,sessionId:session,nativeSessionId:session,sessionSeeded:true});},
    async send(){emit({status:'running',runId:null});emit({status:'running',runId:run,turnId:run,inputAccepted:true});active=()=>emit({status:'completed',cleanup:'confirmed',usage,skills,activity:result.activity,shellEnabled:true,shellResults:result.shellResults,ownedRunIds:[run],
      messages:[{id:'saved-answer',kind:'agentMessage',text:result.text}]});},
    async disconnect(){emit({status:'unavailable',permissionVerified:false,cleanup:'confirmed',pending:null});}
  };
}
const options={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,runtimeFactory:runtime};
let controller=await createController(options);
let task,project,sibling,prepared,commands;
if(operation==='seed'){
try{
  const root=path.join(projectsDir,'Recorded original usage');
  await mkdir(root);
  const file='Receipt note Ω.txt', contents='Captured source Ω 😀.\n';
  await writeFile(path.join(root,file),contents);
  const files=[{path:file,hash:createHash('sha256').update(contents).digest('hex')}];
  await controller.dispatch({type:'openProject',path:root});
  sibling=(await controller.dispatch({type:'newTask',mode:'muse',request:'Unrelated chat'})).task.id;
  const picked=await controller.dispatch({type:'newTask',mode:'muse',request:'Original usage and skills'});
  task=picked.task.id;project=picked.activeProject.id;
  const sent=await controller.dispatch({type:'sendMessage',text:'Review the selected document.',files});
  assert.equal(sent.error,null);assert.equal(typeof active,'function');active();
  assert.deepEqual(controller.getState().task.nativeUsage,usage);
  assert.deepEqual(controller.getState().task.skillReceipts,skills);
}finally{await controller.close();}
controller=await createController(options);
}else{assert.equal(operation,'read');}
try{
  const saved=controller.getState().task;
  if(operation==='seed')assert.equal(saved.id,task);
  task=saved.id;project=saved.projectId;assert.deepEqual(saved.skillReceipts,skills);assert.deepEqual(saved.nativeUsage,usage);
  const observed=saved.runs.find(r=>r.runId===run).activities.find(row=>row.id==='visible_file_read');
  assert.equal(observed.output,'Original public tool output Ω.');assert.equal(observed.status,'completed');
  assert.equal(saved.shellResults.length,2);
  assert.equal(saved.shellResults[0].output,shellOutput);assert.equal(saved.shellResults[1].output.length,65536);
  assert.equal(saved.shellResults[1].output.charCodeAt(65535),0xd83d);assert(saved.shellResults[1].truncated);
  commands=saved.shellResults.map(({output,...row})=>({...row,units:output.length,digest:createHash('sha256').update(Buffer.from(output,'utf16le')).digest('hex')}));
  const receipt=saved.contextSummary.receipt;assert.match(receipt.promptHash,/^[a-f0-9]{64}$/);assert.equal(receipt.sources[0].path,'Receipt note Ω.txt');
  prepared={version:receipt.version,promptHash:receipt.promptHash,revision:receipt.revision,historyMode:receipt.historyMode,characters:receipt.characters,
    messages:receipt.messages.length,shortened:receipt.messages.filter(m=>m.truncated).length,
    personal:receipt.instructions.personal,project:receipt.instructions.project,sources:receipt.sources,
    instructionSnapshot:{version:1,personal:receipt.instructionSnapshot.personal,project:receipt.instructionSnapshot.project}};
}finally{await controller.close();}
console.log(JSON.stringify({project,task,sibling,commands,report:{usage,skills,prepared}}));
