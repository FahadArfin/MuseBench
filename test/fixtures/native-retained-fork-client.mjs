import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedChatForkClient} from '../../src/shared/native-retained-chat-fork.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
const [generation,expected,encoded]=process.argv.slice(2),params=JSON.parse(encoded),method='code.chat.fork';
const lines=createInterface({input:process.stdin});let n=0;const requestId=()=>'native-fork-'+(++n);
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
try{
 const client=createRetainedChatForkClient({generation,params,exchange,requestId});
 await assert.rejects(client.submit());await client.hello();
 const stale=await exchange({protocol:2,generation,kind:'request',requestId:requestId(),method,params:{...params,messageId:'different-message'}});
 assert.equal(stale.result.outcome,'rejected');
 const r=await client.submit();await assert.rejects(client.submit());
 const {before,after}=await exchange({fixture:'observed-source'});
 const op=createBoundCodeOperation({operationId:r.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(op,before,after);
 assert.equal(r.outcome,expected);assert.equal(original.outcome,expected);
 if(expected==='applied'){
   assert.deepEqual(r.value,original.value);
   assert.notEqual(after.task.nativeSession.id,before.task.nativeSession.id);
   assert.equal(after.task.forkReceipts.at(-1).status,'released');
   assert.equal(after.task.chatRelation.messageId,params.messageId);
 }else{
   assert.equal(before.task.id,after.task.id);assert.equal(after.task.forkReceipts.at(-1).status,'unknown');
 }
}finally{lines.close();process.stdin.destroy();}
