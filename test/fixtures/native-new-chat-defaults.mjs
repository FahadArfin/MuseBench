import assert from 'node:assert/strict';
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {validateRunOptions} from '../../src/shared/run-options.mjs';
import {readPreferences,writePreferences,PREFERENCES_KEY} from '../../src/ui/preferences.mjs';

const [action,dataDir,projectsDir,...ids]=process.argv.slice(2);
const file=join(dataDir,'settings-local-storage.json');
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const data=action==='seed'?{}:JSON.parse(await readFile(file,'utf8'));
const storage={getItem:key=>data[key]??null,setItem:(key,value)=>{data[key]=value;}};
if(action==='seed'){
    assert.equal(writePreferences({...readPreferences(storage),defaultReasoning:'xhigh',defaultApproval:'auto',notificationSound:true},storage),true);
    // A different local preference and a future compatible property must survive a native edit.
    const saved=JSON.parse(data[PREFERENCES_KEY]);saved.futureSetting={field:'keep'};data[PREFERENCES_KEY]=JSON.stringify(saved);
    await writeFile(file,JSON.stringify(data),{flag:'wx'});
    const c=await createController(options);
    try {
        const dir=join(projectsDir,'Default settings');await mkdir(dir);
        assert.equal((await c.dispatch({type:'openProject',path:dir})).error,null);
        const state=await c.dispatch({type:'newTask',request:'Original chat',mode:'manual'});
        assert.equal(state.error,null);console.log(JSON.stringify({project:state.activeProject.id,original:state.task.id}));
    } finally {await c.close();}
}else if(action==='verify'){
    const prefs=readPreferences(storage);
    assert.equal(prefs.autoPreviewFiles,false);
    assert.equal(prefs.musePredictions,true);
    assert.equal(prefs.defaultReasoning,'minimal');assert.equal(prefs.defaultApproval,'ask');assert.equal(prefs.notificationSound,false);assert.equal(prefs.notifyAttention,true);assert.equal(prefs.notifyCompletion,true);
    assert.deepEqual(JSON.parse(data[PREFERENCES_KEY]).futureSetting,{field:'keep'});
    // A new native chat defers model choice to the signed-in provider. A
    // hardcoded model can prevent dispatch when the local catalog is empty.
    const appOptions=validateRunOptions({reasoning:prefs.defaultReasoning,approval:prefs.defaultApproval});
    assert.equal(Object.hasOwn(appOptions,'model'),false);
    const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
    try {
        const get=id=>JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
        assert.deepEqual(get(ids[0]).runOptions,validateRunOptions());
        assert.deepEqual(get(ids[1]).runOptions,appOptions);assert.equal(get(ids[1]).mode,'manual');
        assert.deepEqual(get(ids[2]).runOptions,appOptions);assert.equal(get(ids[2]).mode,'muse');
    } finally {db.close();}
    const c=await createController(options);
    try {assert.deepEqual(c.getState().task.runOptions,appOptions);console.log('true');} finally {await c.close();}
}else{throw Error('Unexpected action');}
