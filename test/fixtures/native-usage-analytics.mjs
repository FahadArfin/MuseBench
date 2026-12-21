import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {MUSE_PLANS} from '../../src/shared/billing-plans.mjs';
import {createAnalyticsStore} from '../../src/controller/analytics.mjs';

const [dataDir,projectsDir,clock]=process.argv.slice(2);
const now=clock==='current'?new Date():new Date('2026-12-01T13:30:45.123Z');
const midnight=Date.parse(now.toISOString().slice(0,10)+'T00:00:00.000Z');
const midnightOffset=(days,ms=0)=>new Date(midnight+days*86_400_000+ms).toISOString();
const original=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
const tasks=[];
try {
    for (const name of ['Activity Ω','Activity 月']) {
        const root=join(projectsDir,name);await mkdir(root);
        assert.equal((await original.dispatch({type:'openProject',path:root})).error,null);
        for (const title of ['Shared title','Other '+name,'Third '+name]) {
            const state=await original.dispatch({type:'newTask',mode:'muse',request:title});
            assert.equal(state.error,null);tasks.push(state.task);
        }
    }
} finally {await original.close();}
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
try {
    const store=createAnalyticsStore(db);
    const future=clock==='current'?midnightOffset(1):new Date(now.getTime()+1).toISOString();
    const moments=[now.toISOString(),midnightOffset(0,-1),midnightOffset(-6),midnightOffset(-6,-1),midnightOffset(-29),future];
    tasks.forEach((task,i)=>{
        const at=moments[i];
        const row={...task,title:i===1?task.title+String.fromCharCode(0)+'hidden suffix':task.title,messages:[{id:'user-1',role:'user',at,text:'private fixture body'},{id:'user-2',role:'user',at},{id:'assistant',role:'assistant',at}],
            runs:[{id:'local-run',runId:'remote-fixture-id',startedAt:at,activities:[{id:'tool-1',kind:'tool',tool:i%2?'read':'list'},{id:'tool-2',kind:'tool',tool:'invalid argument ignored'},{id:'agent',kind:'agent'}]}],
            skillReceipts:[{id:i%2?'alpha':'beta',runId:'remote-fixture-id',callId:'skill'}]};
        store.sync(row);store.sync(row);
    });
    const reports=[[7,0],[7,1],[30,0],[30,52]].map(([days,offset])=>store.read({days,offset,now}));
    assert.deepEqual(reports[0].totals,{messages:6,tools:6,agents:3,skills:3});
    assert.equal(reports[1].totals.messages,2);assert.equal(reports[2].topChats.length,5);assert.equal(reports[3].tools.length,0);
    if(clock==='large-period'){
        const at=midnightOffset(-45);
        db.prepare(`WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<250001)
            INSERT INTO analytics_events SELECT ?, 'large-'||n, 'tools', ?, CASE WHEN n%2=1 THEN 'read' ELSE 'list' END FROM seq`).run(tasks[0].id,at);
        const large=store.read({days:7,offset:6,now});
        assert.equal(large.totals.tools,250001);
        reports.push(large);
    }
    console.log(JSON.stringify({now:now.valueOf(),reports,plans:MUSE_PLANS}));
} finally {db.close();}
