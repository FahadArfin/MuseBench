import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedChildInspectionClient} from '../../src/shared/native-retained-child-inspection.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {projectChildRead} from '../../src/runtime/child-inspection.mjs';

const [generation,childSessionId,encoded]=process.argv.slice(2);
const params=JSON.parse(encoded),method='code.child.inspect';
const lines=createInterface({input:process.stdin});
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
let n=0;
const requestId=()=>'inspect-request-'+(++n);
const frame=(m,p)=>({protocol:2,generation,kind:'request',requestId:requestId(),method:m,params:p});
try{
 const client=createRetainedChildInspectionClient({generation,childSessionId,params,exchange,requestId});
 await assert.rejects(client.submit());await client.hello();
 const crossed=await exchange(frame('code.child.readResult',params));
 assert.equal(crossed.error.code,'unavailable');
 const stale=await exchange(frame(method,{...params,revision:params.revision+1}));
 assert.equal(stale.result.outcome,'rejected');
 await assert.rejects(client.readContent('not-issued'));
 const r=await client.submit();assert.equal(r.outcome,'applied');await assert.rejects(client.submit());
 const value=structuredClone(r.value),ref=value.data.history.items;
 assert.equal(ref.records,103);value.data.history.items=await client.readContent(ref.bodyRef);
 const read=await exchange({fixture:'observed-child-read'});
 const {sessionId,itemId,revision}=params,target={sessionId,itemId,revision,childSessionId};
 const row={...target,status:'ready',readAt:value.readAt,data:projectChildRead(read,target)};
 const operation=createBoundCodeOperation({operationId:r.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(operation,{}, {projects:[],activeProject:{id:params.target.projectId},task:{id:params.taskId},
  runtime:{permissionVerified:true,sessionId,children:{items:[target]},childInspections:[row]}});
 assert.equal(original.outcome,'applied');assert.deepEqual(value,original.value);
 assert.deepEqual(value.data.tokens,{promptTokens:3,outputTokens:7,totalTokens:10});
 assert.equal(value.data.history.items.at(-1).recordedAt,'2026-11-05T01:34:05.678Z');
 assert.ok(value.data.history.shortened);assert.equal(value.data.history.omittedItems,1);
 assert.equal(JSON.stringify(value).includes('private'),false);
 assert.throws(()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',method,requestId:r.operationId,result:r},generation,'ordinary-code-v1'));
}finally{lines.close();process.stdin.destroy();}
