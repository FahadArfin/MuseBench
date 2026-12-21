import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedSessionRecoveryClient} from '../../src/shared/native-retained-session-recovery.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';

const [generation,savedSessionId,encoded,expected]=process.argv.slice(2);
const params=JSON.parse(encoded),method='code.session.recover';
const lines=createInterface({input:process.stdin});let sequence=0;
const requestId=()=>'native-recover-'+(++sequence);
const exchange=async frame=>{const answer=once(lines,'line');process.stdout.write(JSON.stringify(frame)+'\n');return JSON.parse((await answer)[0]);};
try {
  const client=createRetainedSessionRecoveryClient({generation,params,savedSessionId,requestId,exchange});
  await assert.rejects(client.submit());await client.hello();
  const stale=await exchange({protocol:2,kind:'request',generation,requestId:requestId(),method,
    params:{...params,choice:params.choice==='fresh'?'continue':'fresh'}});
  assert.equal(stale.result.outcome,'rejected');
  const result=await client.submit();await assert.rejects(client.submit());
  const {before,after}=await exchange({fixture:'observed-source'});
  assert.equal(before.task.nativeSession.id,savedSessionId);
  const operation=createBoundCodeOperation({operationId:result.operationId,method,params},{capabilities:['code.fixture.runtime']});
  const original=outcomeForBoundCode(operation,before,after);
  assert.equal(result.outcome,expected);assert.equal(original.outcome,expected);
  if(expected==='applied')assert.deepEqual(result.value,original.value);
  assert.deepEqual(after.task.messages,before.task.messages);
  if(params.choice==='fresh'){assert.equal(after.runtime.cleanup,'confirmed');assert.equal(after.task.nativeSession,null);}
} finally {lines.close();process.stdin.destroy();}
