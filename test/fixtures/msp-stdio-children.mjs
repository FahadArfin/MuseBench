// Drive the pinned client and Rust through the same disposable parent, without any CLI or account.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {spawnMspConnection} from '@muse-code/sdk';

const itemId='observed-child',childSession='native-child-session',subagent='native-subagent';
const command='019acc17-57c3-730f-a838-84c9ee44b1da';
const item={itemId,revision:7,kind:'subagent',status:'completed',controlStatus:'resultReady',subagentId:subagent,childSessionId:childSession};

export function childProbeArgs(mode,workspace,openCommand,parent){
 const result=mode.includes('result');
 return [result?'--stdio-child-result':'--stdio-child-inspect',workspace,openCommand,parent,itemId,mode.endsWith('stale')?'6':'7',...(result?[command]:[])];
}

export function childReply(id,mode,base,parent){
 if(id===3){
  if(!mode.endsWith('pending'))base.pendingRequests=[];
  base.history.snapshot.state.items.push(item);
 }
 if(id!==5)return base;
 if(mode.includes('result'))return {commandId:mode.endsWith('wrong-ack')?'other':command,status:'accepted'};
 return {session:{sessionId:childSession,kind:'subagent',parentSessionId:mode.endsWith('foreign')?'another-parent':parent,workspaceRoot:'private-workspace-path',status:'completed'},
  history:{mode:'inline',items:[{itemId:'last',kind:'agentMessage',text:'Private child activity 🌙',status:'completed',rawContent:'private-secret'}]}};
}

export function childNotice(id,mode,bytes,parent){
 const notice=(revision)=>JSON.stringify({jsonrpc:'2.0',method:'item/completed',params:{sessionId:parent,item:{...item,revision}}})+'\n';
 if(id===5&&mode.endsWith('lost'))return '';
 if(id===5&&mode.endsWith('superseded'))return bytes+notice(8);
 if(id===5&&mode.endsWith('rejected'))return JSON.stringify({jsonrpc:'2.0',id,error:{code:-32030,message:'private failure',data:{kind:'commandRejected'}}})+'\n';
 if(id===5&&mode.endsWith('uncertain'))return JSON.stringify({jsonrpc:'2.0',id,error:{code:-32000,message:'private failure',data:{kind:'internal'}}})+'\n';
 return bytes;
}

const frames=s=>s.trim().split('\n').map(line=>JSON.parse(line));

export async function checkChildInterop({binary,spawnOptions,self,dir,sdkCapture,runtimeParams,commandId,sessionId,nativeAccess}){
 for(const result of [false,true]){
  const mode='resume-child-'+(result?'result':'inspect');
  const peer=spawnMspConnection({command:process.execPath,args:[self,'server',sdkCapture,mode],cwd:dir,shutdownTimeoutMs:5000});
  const sdk=await peer.initialize(runtimeParams);
  try{
   await sdk.connection.request('permissionProfile/list',{});
   await sdk.connection.command('session/resume',{sessionId,excludeItems:false,history:'snapshot'},{commandId,maxAttempts:1});
   await sdk.connection.request('session/read',{sessionId});
   if(result)await sdk.connection.command('subagent/readResult',{sessionId,subagentId:subagent},{commandId:command,maxAttempts:1});
   else await sdk.connection.request('session/read',{sessionId:childSession,excludeItems:false});
  }finally{assert.equal((await sdk.close()).code,0);}
  const native=await nativeAccess(binary,spawnOptions,mode,true);
  assert.equal(native.code,0);assert.deepEqual(frames(native.lines),frames(await readFile(sdkCapture,'utf8')));
  assert.deepEqual(native.receipt,{method:result?'subagent/readResult':'session/read',outcome:result?'accepted':'verified'});
 }
 for(const [mode,code,outcome] of [
  ['inspect-foreign',10],['inspect-stale',10],['inspect-superseded',0,'stale'],['result-pending',10],['result-wrong-ack',0,'unknown'],
  ['result-rejected',0,'rejected'],['result-uncertain',0,'unknown'],['result-lost',15,'unknown']
 ]){
  const run=await nativeAccess(binary,spawnOptions,'resume-child-'+mode,true);
  assert.equal(run.code,code,mode);assert.equal(run.receipt?.outcome,outcome,mode);
  const sent=frames(run.lines).filter(frame=>frame.id===5);
  assert.equal(sent.length,mode.endsWith('stale')||mode.endsWith('pending')?0:1,mode);
 }
}
