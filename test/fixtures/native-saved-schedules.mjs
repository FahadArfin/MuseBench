import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {execFileSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {createController,scheduleRootIdentity} from '../../src/controller/index.mjs';
import {createCodeSchedules} from '../../src/controller/code-schedules.mjs';

const [action,dataDir,projectsDir]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const file=join(dataDir,'musebench.sqlite');
if(action==='electron-root'){
    assert.equal(process.versions.electron,'45.0.0');
    const id=await scheduleRootIdentity(dataDir);
    console.log(JSON.stringify(id));
}else if(action==='seed'){
    const c=await createController(options);
    let project,task,other;
    try {
        for(const name of ['Other schedule owner','Selected schedule owner']){
            const dir=join(projectsDir,name);await mkdir(dir);
            const opened=await c.dispatch({type:'openProject',path:dir});
            assert.equal(opened.error,null);other=project;project=opened.activeProject;
        }
        const reply=await c.dispatch({type:'newTask',request:'Saved schedule inspection',mode:'manual'});
        assert.equal(reply.error,null);task=reply.task.id;
    }finally{await c.close();}
    let time=Date.parse('2020-01-01T00:00:00.000Z');
    const db=new DatabaseSync(file);
    let engines=['node'];
    try{
        const sched=createCodeSchedules(db,{now:()=>time});
        const rootId=await scheduleRootIdentity(project.root);
        const save=(title,p=project,identity=rootId)=>sched.save({spec:{title,projectId:p.id,prompt:'Review offline notes',intervalMinutes:60,
            startAt:'2020-01-01T01:00:00.000Z',maxRuns:3,runOptions:{reasoning:'medium',approval:'ask',budget:'standard'},fullAccess:false}},p.root,identity);
        let desktopRoot=rootId;
        if(process.env.MUSEBENCH_TEST_ELECTRON_NODE){
            // Optional original comparison artifact. ELECTRON_RUN_AS_NODE suppresses all app initialization.
            desktopRoot=JSON.parse(execFileSync(process.env.MUSEBENCH_TEST_ELECTRON_NODE,
                [fileURLToPath(import.meta.url),'electron-root',project.root],
                {encoding:'utf8',windowsHide:true,timeout:6000,env:{...process.env,ELECTRON_RUN_AS_NODE:'1'}}));
            assert.match(desktopRoot,/^[a-f0-9]{64}$/);engines.push('electron');
        }
        const due=save('Overdue'),hist=save('Historical',project,desktopRoot),interrupted=save('Interrupted');
        save('Folder replaced',project,'0'.repeat(64));
        save('Other private title',other,await scheduleRootIdentity(other.root));
        for(const row of [due,hist,interrupted])sched.enable(row.id,row.revision,true);
        time=Date.parse('2020-01-01T01:00:00.000Z');
        // Only the in-memory clock and SQLite ledger participate. No runtime exists.
        const completed=sched.claim(hist.id);sched.settle(hist.id,completed.run.id,'completed','Saved receipt');
        sched.claim(interrupted.id);
    }finally{db.close();}
    console.log(JSON.stringify({project:project.id,task,engines}));
}else if(action==='verify'){
    // Examine raw state before the original startup has any chance to recover it.
    const db=new DatabaseSync(file,{readOnly:true});
    try{
        const rows=db.prepare('SELECT json FROM code_schedules').all().map(r=>JSON.parse(r.json));
        assert.equal(rows.length,4);
        const get=title=>rows.find(row=>row.spec.title===title);
        const late=get('Overdue');assert.equal(late.enabled,false);assert.equal(late.attempts,0);
        assert.equal(late.nextAt,'2020-01-01T01:00:00.000Z');assert.equal(late.revision,3);
        assert.equal(late.reason,'Paused. A current run continues until stopped.');
        assert.equal(get('Historical'),undefined);
        const interrupted=get('Interrupted');assert.equal(interrupted.active,null);assert.equal(interrupted.enabled,false);
        assert.equal(interrupted.history[0].status,'uncertain');assert.equal(interrupted.outcomes,1);
        assert.equal(interrupted.history[0].spec,undefined);assert.equal(interrupted.attempts,1);
        assert.equal(interrupted.history[0].reason,'MuseBench restarted before the outcome was confirmed. This request will not be replayed.');
        assert.equal(get('Folder replaced').revision,1);assert.equal(get('Other private title').revision,1);
    }finally{db.close();}
    const c=await createController(options);
    try{const s=c.readCodeSchedules();assert.equal(s.available,false);assert.equal(s.rows.length,4);
        assert.equal(s.rows.find(r=>r.spec.title==='Interrupted').history.length,1);assert.ok(s.timezone);
        console.log('true');
    }finally{await c.close();}
}else{throw Error('Unexpected fixture action');}
