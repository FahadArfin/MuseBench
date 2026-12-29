import {inspectProjectActions} from './project-actions.mjs';
import {createHash} from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import {isDeepStrictEqual} from 'node:util';
import {createJobSpawner} from '../runtime/windows-job.mjs';
import {codeError} from '../shared/native-code-protocol.mjs';

export const ordinaryCheck=Symbol('reviewed ordinary direct Node check');
const NODE_SHA='33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b';
const fail=message=>{throw codeError('stale',message);};
const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
export function directNodeScript(command){
 // Deliberately not an npm interpreter. No shell, PATH resolution, implicit
 // tests, globs, flags loading code, environment assignments, or argv text.
 if(typeof command!=='string'||command.length>8192||!/^node (?:--test )?[A-Za-z0-9_./-]+\.(?:mjs|cjs|js)(?: [A-Za-z0-9_./-]+\.(?:mjs|cjs|js))*$/.test(command))throw codeError('unavailable','Only direct Node scripts with explicit relative JavaScript files are supported. npm lifecycle, PATH and environment are not emulated.');
 const args=command.slice(5).split(' '),files=args[0]==='--test'?args.slice(1):args;
 if(args[0]!=='--test'&&files.length!==1||files.some(file=>path.posix.isAbsolute(file)||file.split('/').some(part=>!part||part==='..')||file.startsWith('-')))throw codeError('unavailable','Use one direct Node file, or node --test with explicit relative files.');
 return args;
}
async function identity(file,{directory=false,max=128*1024*1024}={}){
 let current=path.parse(file).root;if(!path.isAbsolute(file))fail('An absolute retained project path is required.');
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);if((await fs.lstat(current)).isSymbolicLink())fail('Linked project or tool paths cannot run checks.');}
 const h=await fs.open(file,'r');try{const s=await h.stat();if(directory?!s.isDirectory():!s.isFile()||s.nlink!==1||s.size>max)fail('Project check input is not a bounded regular file.');const bytes=directory?null:await h.readFile(),named=await fs.lstat(file);if(process.platform!=='win32'&&s.dev!==named.dev||s.ino!==named.ino||s.size!==named.size||s.mtimeMs!==named.mtimeMs)fail('Project check input changed.');return{dev:s.dev,ino:s.ino,size:s.size,mtimeMs:s.mtimeMs,...(bytes?{sha256:digest(bytes),bytes}:{})};}finally{await h.close();}
}
const stamp=({bytes,...value})=>value;
export async function createOrdinaryProjectChecks({helperPath,nodePath=process.execPath,profile,assertCurrent,authorizeProject}={}){
 if(process.platform!=='win32'||typeof assertCurrent!=='function'||typeof authorizeProject!=='function'||!path.isAbsolute(profile??''))throw codeError('unavailable','Windows-owned project checks are unavailable.');
 // This constructor is called only by the authenticated ordinary source, after
 // the native parent has verified its sealed package and admitted helper path.
 // Snapshot that current package image here; no wire/action supplies a digest.
 await assertCurrent();const admittedHelper=stamp(await identity(helperPath));await assertCurrent();
 const spawn=createJobSpawner({helperPath}),plans=new WeakSet(),actionPlans=new WeakSet();let unknown=false;
 async function capture(project,{optionalPackage=false}={}){
  if(unknown)throw codeError('unknown','Previous check cleanup is unconfirmed. Reopen the source.');
  await assertCurrent();if(await authorizeProject(project.root)!==project.root)fail('Reviewed project root changed.');
  const [root,pkg,node,job]=await Promise.all([identity(project.root,{directory:true}),identity(path.join(project.root,'package.json'),{max:1024*1024}).catch(error=>{if(optionalPackage&&error.code==='ENOENT')return{missing:true};throw error;}),identity(nodePath),identity(helperPath)]);
  if(node.sha256!==NODE_SHA||!isDeepStrictEqual(stamp(job),admittedHelper))throw codeError('unavailable','The pinned Node or Windows Job helper identity is unavailable.');
  const json=pkg.missing?{}:JSON.parse(pkg.bytes.toString('utf8')),scripts={};for(const [k,v]of Object.entries(json.scripts??{}))if(/^\w[\w:.-]*$/.test(k)&&typeof v==='string')scripts[k]=v;
  if(!isDeepStrictEqual(scripts,project.scripts??{}))fail('Refresh and review the current package scripts first.');
  await assertCurrent();const plan=Object.freeze({optionalPackage,root:project.root,rootIdentity:{dev:root.dev,ino:root.ino},packageIdentity:stamp(pkg),nodeIdentity:stamp(node),helperIdentity:stamp(job),scripts:Object.freeze(scripts)});plans.add(plan);return plan;
 }
 function owned(args,cwd){
  // Explicit fixed PATH avoids the Windows fallback to the owner's ambient PATH.
  const env={PATH:path.dirname(nodePath),PATHEXT:'.EXE',SystemRoot:process.env.SystemRoot??'C:\\Windows',USERPROFILE:profile,HOME:profile,APPDATA:path.join(profile,'Roaming'),LOCALAPPDATA:path.join(profile,'Local'),TEMP:profile,TMP:profile,NO_COLOR:'1',BROWSER:'none'};
  const child=spawn(nodePath,args,{cwd,env});child.once('close',()=>{if(!child.cleanupConfirmed)unknown=true;});return child;
 }
 async function captureActions(project){
  const projectPlan=await capture(project,{optionalPackage:true}),view=await inspectProjectActions(project.root);await assertCurrent();
  const plan=Object.freeze({project:projectPlan,view});actionPlans.add(plan);return plan;
 }
 async function prepareAction(plan,actionId,revision,project){
  if(!actionPlans.has(plan))fail('Review the current original action definitions first.');const fresh=await captureActions(project);if(!isDeepStrictEqual(plan,fresh)||plan.view.revision!==revision)fail('Project action definition or source identity changed after review.');
  const row=plan.view.actions.find(a=>a.id===actionId);if(!row?.supported)throw codeError('unavailable','This saved action has no supported command.');const expected={...row,platform:plan.view.platform,revision},args=directNodeScript(row.command),folder=await identity(row.folder,{directory:true});
  for(const file of args.filter(a=>a!=='--test'))await identity(path.join(row.folder,file),{max:16*1024*1024});
  return{async launch(name,latest,actual){if(name!==null||!isDeepStrictEqual(actual,expected))fail('Resolved named action changed.');const current=await captureActions(latest);if(!isDeepStrictEqual(plan,current))fail('Reviewed action definition changed before execution.');const currentFolder=await identity(row.folder,{directory:true});if(folder.dev!==currentFolder.dev||folder.ino!==currentFolder.ino)fail('Reviewed action folder changed.');for(const file of args.filter(a=>a!=='--test'))await identity(path.join(row.folder,file),{max:16*1024*1024});await assertCurrent();return owned(args,row.folder);}};
 }
 async function prepare(plan,names,project){
  if(!plans.has(plan)||!names.length||names.length>8)fail('Review the current complete package scripts first.');
  const current=await capture(project);if(!isDeepStrictEqual(plan,current))fail('Package, project or tool identity changed after review.');
  const commands=new Map();for(const name of names){if(!Object.hasOwn(plan.scripts,name))fail('Reviewed script was removed.');const args=directNodeScript(plan.scripts[name]);for(const file of args.filter(a=>a!=='--test'))await identity(path.join(plan.root,file),{max:16*1024*1024});commands.set(name,args);}
  return{async launch(name,latest){if(!commands.has(name))fail('Script was not included in the confirmed run.');const current=await capture(latest);if(!isDeepStrictEqual(plan,current))fail('Reviewed package or tools changed before execution.');for(const file of commands.get(name).filter(a=>a!=='--test'))await identity(path.join(plan.root,file),{max:16*1024*1024});await assertCurrent();
   return owned(commands.get(name),plan.root);
  }};
 }
 return{capture,prepare,captureActions,prepareAction};
}

export function assertOrdinaryCheck(method,params,review,state,selection){
 if(!review||review.assertCurrent()!==true||!isDeepStrictEqual(review.selection,selection)||!isDeepStrictEqual(params.target,selection.target)||params.expected.selection!==selection.selection||!selection.target?.taskId||state.task?.id!==selection.target.taskId)fail('Review the current project, chat and check first.');
 if(method==='code.work.stop'){
  const current=state.workActivity?.find(row=>row.kind==='check'&&row.id===params.id&&row.taskId===params.taskId&&row.projectId===selection.target.projectId);
  if(!current?.canStop||current.controlId!==params.controlId||review.controlId!==params.controlId||params.taskId!==selection.target.taskId||params.id!=='check:'+review.checkId||state.task.check?.id!==review.checkId||state.task.check.status!=='running')fail('The reviewed local check control changed.');
  return;
 }
 if(method==='code.check.cancel'){if(!review.checkId||state.task.check?.id!==review.checkId||state.task.check.status!=='running')fail('The reviewed running check changed.');return;}
 if(state.task.archived||state.task.reviewContract)fail('Restore an editable chat before running project code.');
 const project=state.activeProject;if(method==='code.worktree.setup'&&(!isDeepStrictEqual(project?.worktree,review.managed)||params.projectId!==project?.id))fail('The selected managed worktree changed.');if(method==='code.actions.run'&&(params.projectId!==selection.target.projectId||params.taskId!==selection.target.taskId||params.revision!==review.actionSource?.revision))fail('The reviewed named action changed.');if(!review.source||!review.plan||project?.id!==selection.target.projectId||project.root!==review.source.root||state.task.revision!==review.source.taskRevision||!isDeepStrictEqual(project.scripts,review.source.scripts)||!isDeepStrictEqual(project.validationScripts,review.source.validationScripts))fail('Refresh and review the current source and package scripts first.');
}
