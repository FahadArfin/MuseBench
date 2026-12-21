// Original source-snapshot and run-change cold oracle for temporary Windows profiles.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdir,readFile,realpath,writeFile} from 'node:fs/promises';
import {join,relative,isAbsolute,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {DatabaseSync} from 'node:sqlite';
import {createSourceSnapshots} from '../../src/controller/source-snapshots.mjs';
import {originalChange} from './native-cold-exec-changes.mjs';

const [action,data,projects,task,flavor,runId]=process.argv.slice(2);
assert.ok(['plain','git','damaged'].includes(flavor));
const fixtures=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const origin=relative(fixtures,await realpath(data)).split(sep);
assert.match(origin[0],/^a2-[a-f0-9]{32}$/);
assert.equal(origin.at(-1),'source-data');
const approved=join(fixtures,origin[0]);
const allocatedProjects=relative(approved,await realpath(projects));
assert.ok(allocatedProjects && !isAbsolute(allocatedProjects) && !allocatedProjects.startsWith('..'));

const db=new DatabaseSync(join(data,'musebench.sqlite'),{readOnly:true});
const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
assert.equal(app.task.id,task);
const root=app.activeProject.root, child=relative(projects,root);
assert.ok(child && !isAbsolute(child) && !child.startsWith('..'));
const oracle=join(data,'fixture-source-oracle');
const source=createSourceSnapshots({directory:join(oracle,'objects'),
 excluded:name=>name==='.git'||name.startsWith('.env'),excludedPatterns:['.git','.env*']});
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const baselineFile=join(oracle,'before.json');
try{
 if(action==='setup'){
  await mkdir(oracle,{recursive:true});
  await writeFile(join(root,'remove.txt'),'Gone after dispatch\n',{flag:'wx'});
  await writeFile(join(root,'keeper.txt'),'Unchanged sibling\n',{flag:'wx'});
  await writeFile(join(root,'edit.txt'),'head\nold\nend\n',{flag:'wx'});
  await writeFile(join(root,'large.txt'),'a'.repeat(131073),{flag:'wx'});
  await writeFile(join(root,'binary.bin'),Buffer.from([0,1,2]),{flag:'wx'});
  await writeFile(join(root,'.env.fixture'),'excluded inert fixture',{flag:'wx'});
  if(flavor==='git'){
   const env={...process.env,GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'NUL',GIT_TERMINAL_PROMPT:'0'};
   const git=(...args)=>execFileSync('git',['-C',root,...args],{env,windowsHide:true,stdio:'pipe'});
   git('init','-q','--template='); git('config','core.ignorecase','true');
   await writeFile(join(root,'.gitignore'),'*.log\n!/created.txt\n');
   await writeFile(join(root,'ignored.log'),'private ignored fixture file\n');
   await writeFile(join(root,'tracked.log'),'tracked even though ignored\n');
   git('add','--','.gitignore','package.json','note.md','remove.txt','keeper.txt','edit.txt','large.txt','binary.bin');
   git('add','-f','--','tracked.log');
  }
  const before=await source.snapshot(root,{verify:true});
  assert.equal(before.files['.env.fixture'],undefined);
  if(flavor==='git'){assert.ok(before.files['tracked.log']);assert.equal(before.files['ignored.log'],undefined);}
  await writeFile(baselineFile,JSON.stringify(before));
  process.stdout.write(JSON.stringify({root,revision:before.revision}));
 }else if(action==='verify'){
  const row=db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(task,runId);
  const change=JSON.parse(row.json);
  const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE task_id=? AND id=?').get(task,runId).json);
  assert.equal(receipt.result,'completed'); assert.equal(receipt.acceptance,'accepted');
  const before=JSON.parse(await readFile(baselineFile,'utf8'));assert.equal(receipt.revision,before.revision);
  if(flavor==='damaged'){
   assert.equal(change.status,'unavailable');assert.ok(change.reason);
   assert.equal(change.files,undefined);
   assert.equal(await readFile(join(data,'source-objects',hash('New source object\n')),'utf8'),'invalid prior bytes');
  }else{
   assert.equal(change.status,'complete');
   const after=await source.snapshot(root,{verify:true});
   const expected=originalChange({taskId:task,runId,root,before,after});
    for(const [key,value] of Object.entries(expected)){
     if(key==='createdAt'||key==='capturedAt')continue;
     assert.deepEqual(change[key],value,key);
    }
    assert.deepEqual(change.capturedFiles.map(r=>r.path),['binary.bin','created.txt','edit.txt','large.txt','remove.txt']);
    assert.deepEqual(change.files.map(r=>[r.additions,r.deletions]),[[0,0],[1,0],[1,1],[0,0],[0,1]]);
    assert.equal(change.files[0].binary,true);assert.equal(change.files[3].omitted,true);
    assert.equal(change.afterFiles['large.txt'].text,undefined);assert.ok(change.afterFiles['large.txt'].object);
    const originalStore=createSourceSnapshots({directory:join(data,'source-objects')});
    try{for(const v of [...Object.values(change.beforeFiles),...Object.values(change.afterFiles)])if(v.object)await originalStore.verify(v);}finally{await originalStore.close();}
    assert.equal(await readFile(join(data,'source-objects',hash('New source object\n')),'utf8'),'New source object\n');
    assert.equal(await readFile(join(root,'keeper.txt'),'utf8'),'Unchanged sibling\n');
  }
  process.stdout.write(JSON.stringify({status:change.status,revision:change.revision??null,files:change.capturedFiles??[],verified:true}));
 }else throw Error('unknown action');
}finally{db.close();await source.close();}
