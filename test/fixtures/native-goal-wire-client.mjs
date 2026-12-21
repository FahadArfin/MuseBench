import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRestrictedGoalClient} from '../../src/shared/native-restricted-goal.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';

const [generation,encoded]=process.argv.slice(2),params=JSON.parse(encoded),method='code.goal.continue';
const lines=createInterface({input:process.stdin});let n=0;const requestId=()=>`goal-wire-${++n}`;
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
try{
 const client=createRestrictedGoalClient({generation,params,exchange,requestId});
 await assert.rejects(client.submit());await client.hello();
 const stale=await exchange({protocol:2,generation,kind:'request',requestId:requestId(),method,params:{...params,expected:{selection:'expired'}}});
 assert.equal(stale.result.outcome,'rejected');
 const receipt=await client.submit();await assert.rejects(client.submit());
 const saved=await exchange({fixture:'observed-source'});
 assert.ok(saved.before&&saved.after);
 const op=createBoundCodeOperation({operationId:receipt.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(op,{task:saved.before},{projects:[],task:saved.after});
 assert.equal(receipt.outcome,'applied');assert.deepEqual(receipt.value,original.value);assert.equal(original.outcome,'applied');
 assert.throws(()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',method,requestId:receipt.operationId,result:receipt},generation,'ordinary-code-v1'));
}finally{lines.close();process.stdin.destroy();}
