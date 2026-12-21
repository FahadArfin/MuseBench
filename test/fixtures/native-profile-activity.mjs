import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {profileStats} from '../../src/shared/profile-stats.mjs';

const [dataDir, projectsDir] = process.argv.slice(2);
const options = {dataDir, projectsDir, newProjectsDir:projectsDir, executionPolicy:'ordinary-code-only-v1', schedulePollMs:0};
const controller = await createController(options);
const dates = [[2025,0,10,12], [2026,2,7,23], [2026,2,8,0], [2026,2,8,23], [2026,2,9,1], [2026,2,11,12]];
const ids = [];
try {
    for (const name of ['First project', 'Second project']) {
        const dir=join(projectsDir,name);
        await mkdir(dir);
        assert.equal((await controller.dispatch({type:'openProject',path:dir})).error,null);
        for (let i=0; i<3; i++) {
            const state=await controller.dispatch({type:'newTask',request:`Profile fixture ${name} ${i}`,mode:'manual'});
            assert.equal(state.error,null);
            ids.push(state.task.id);
        }
    }
    assert.equal((await controller.dispatch({type:'setTaskFlags',id:ids[0],pinned:true})).error,null);
    assert.equal((await controller.dispatch({type:'setTaskFlags',id:ids[1],archived:true})).error,null);
} finally { await controller.close(); }

// Give these genuine saved chats fixed dates around the local daylight-saving change.
const db = new DatabaseSync(join(dataDir,'musebench.sqlite'));
try {
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    for(const [i,id] of ids.entries()) {
        const createdAt=new Date(...dates[i]).toISOString();
        app.tasks.find(t=>t.id===id).createdAt=createdAt;
        if(app.task.id===id) app.task.createdAt=createdAt;
        db.prepare("UPDATE tasks SET json=json_set(json,'$.createdAt',?) WHERE id=?").run(createdAt,id);
    }
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
} finally { db.close(); }
const reopened=await createController(options);
try {
    const {projects,tasks}=reopened.getState();
    const now=new Date(2026,2,10,12);
    const ranked=projects.map(p=>({id:p.id,name:p.name,chats:tasks.filter(t=>t.projectId===p.id).length})).sort((a,b)=>b.chats-a.chats);
    const stats=profileStats(tasks,now);
    assert.equal(tasks.length,6); assert.equal(stats.longest,3); assert.equal(stats.current,3);
    assert.equal(tasks.filter(t=>t.archived).length,1);
    console.log(JSON.stringify({now:now.toISOString(),stats,ranked,pinned:tasks.filter(t=>t.pinned&&!t.archived).length,archived:tasks.filter(t=>t.archived).length}));
} finally { await reopened.close(); }
