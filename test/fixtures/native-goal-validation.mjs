// Local-only original controller seed and direct-Node contract oracle.
import assert from 'node:assert/strict';
import {mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {createController} from '../../src/controller/index.mjs';
import {directNodeScript} from '../../src/controller/ordinary-project-checks.mjs';

const [dataDir,projectsDir]=process.argv.slice(2);
assert.deepEqual(directNodeScript('node --test pass.mjs fail.mjs'),['--test','pass.mjs','fail.mjs']);
for(const text of ['node ../unsafe.js','node pass.mjs fail.mjs','node --require pass.mjs'])assert.throws(()=>directNodeScript(text));
const root=join(projectsDir,'Goal validation fixture');await mkdir(root);
await writeFile(join(root,'package.json'),JSON.stringify({name:'synthetic-goal-fixture',scripts:{pass:'node pass.mjs',fail:'node fail.mjs',wait:'node wait.mjs'}}));
await writeFile(join(root,'pass.mjs'),"console.log('synthetic pass');\n");
await writeFile(join(root,'fail.mjs'),"console.error('synthetic failure'); process.exitCode=7;\n");
await writeFile(join(root,'wait.mjs'),"setTimeout(()=>{},30000);\n");
const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
try {
  const opened=await c.dispatch({type:'openProject',path:root});assert.equal(opened.error,null);
  const started=await c.dispatch({type:'newTask',request:'Local validation fixture',mode:'muse'});assert.equal(started.error,null);
  const configured=await c.dispatch({type:'saveValidationProfile',projectId:started.activeProject.id,scripts:['pass','fail','wait']});
  assert.equal(configured.error,null);console.log(JSON.stringify({project:configured.activeProject.id,task:configured.task.id,root}));
} finally {await c.close();}
