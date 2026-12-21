import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {setTimeout as delay} from 'node:timers/promises';
import {createController} from '../../src/controller/index.mjs';

const [data,projects]=process.argv.slice(2);
const root=join(projects,'Schedule history');
await mkdir(root);
let clock=Date.parse('2026-10-31T19:00:00.000Z');
let sent=0,finish;
// The original controller writes the task, baseline, execution receipt and transcript.
// Its injected in-memory peer only emits these fixed fixture status events.
function runtimeFactory(){
    let state={transport:'exec',status:'unavailable',cleanup:'confirmed',permissionVerified:false,messages:[],runId:null,fullAccess:false};
    const listeners=new Set();
    function emit(patch){state={...state,...patch};for(const fn of listeners)fn(structuredClone(state));}
    return {snapshot:()=>structuredClone(state),subscribe:fn=>{listeners.add(fn);return()=>listeners.delete(fn);},
        connect:async({fullAccess})=>{assert.equal(fullAccess,false);emit({status:'idle',sessionId:'fixture',fullAccess,permissionVerified:true});},
        send:async()=>{assert.equal(++sent,1);emit({status:'running',runId:null,messages:[]});emit({status:'running',runId:'original-test',inputAccepted:true});
            finish=()=>emit({status:'completed',cleanup:'confirmed',messages:[{id:'fixture-result',kind:'agentMessage',text:'Saved scheduled conversation result'}]});},
        disconnect:async()=>emit({status:'unavailable',permissionVerified:false,cleanup:'confirmed',pending:null})};
}
const c=await createController({dataDir:data,projectsDir:projects,newProjectsDir:projects,runtimeFactory,scheduleNow:()=>clock,schedulePollMs:0});
let project,original,scheduled,schedule;
try {
    async function act(input){const s=await c.dispatch(input);assert.equal(s.error,null);return s;}
    project=(await act({type:'openProject',path:root})).activeProject.id;
    original=(await act({type:'newTask',request:'Other visible conversation',mode:'manual'})).task.id;
    const created=await act({type:'codeSchedule',operation:'save',spec:{projectId:project,title:'Offline source history',
        prompt:'Review my saved notes.',startAt:new Date(clock+60000).toISOString(),intervalMinutes:15,maxRuns:8,
        runOptions:{reasoning:'high',approval:'ask',budget:'standard'},fullAccess:false}});
    const row=created.codeSchedules[0];schedule=row.id;
    await act({type:'codeSchedule',operation:'enable',id:schedule,expectedRevision:row.revision,confirmed:true});
    clock+=60000;await c.tickCodeSchedules();assert.equal(sent,1);finish();
    for(let i=0;i<100&&c.getState().codeSchedules[0].active;i++)await delay(10);
    let last=c.getState().codeSchedules[0];assert.equal(last.history[0].status,'completed');
    scheduled=last.history[0].taskId;
    for(let i=0;i<3;i++){clock=Date.parse(last.nextAt)+61000;await c.tickCodeSchedules();last=c.getState().codeSchedules[0];}
    assert.deepEqual(last.history.map(r=>r.status),['skipped','skipped','skipped','completed']);
    const saved=await act({type:'selectTask',id:scheduled});
    assert.ok(saved.task.messages.some(m=>m.text==='Saved scheduled conversation result'));
    await act({type:'selectTask',id:original});assert.equal(sent,1);
} finally {await c.close();}
// A legacy/damaged history entry may point to a real but unrelated task.
// Preserve its recorded status while withholding the destination.
const db=new DatabaseSync(join(data,'musebench.sqlite'));
try{
    assert.equal(db.prepare("UPDATE code_schedules SET json=json_set(json,'$.history[0].taskId',?) WHERE id=?").run(original,schedule).changes,1);
}finally{db.close();}
console.log(JSON.stringify({project,original,scheduled,timezone:Intl.DateTimeFormat().resolvedOptions().timeZone}));
