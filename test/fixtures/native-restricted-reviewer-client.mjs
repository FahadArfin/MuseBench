import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRestrictedReviewerClient} from '../../src/shared/native-restricted-reviewer.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';
const [generation,method,details,encoded]=process.argv.slice(2),params=JSON.parse(encoded);
const lines=createInterface({input:process.stdin});let n=0;const requestId=()=>'reviewer-request-'+(++n);
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
try{
 const client=createRestrictedReviewerClient({generation,method,params,exchange,requestId,...JSON.parse(details)});
 await assert.rejects(client.submit());await client.hello();
 const stale=await exchange({protocol:2,generation,kind:'request',requestId:requestId(),method,params:{...params,expected:{selection:'expired'}}});
 assert.equal(stale.result.outcome,'rejected');
 const r=await client.submit();await assert.rejects(client.submit());
 const {before,after}=await exchange({fixture:'observed-source'});
 const op=createBoundCodeOperation({operationId:r.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(op,before,after);
 assert.equal(r.outcome,'applied');assert.deepEqual(r.value,original.value);assert.equal(original.outcome,'applied');
 const ordinary=()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',method,requestId:r.operationId,result:r},generation,'ordinary-code-v1');
 if(method==='code.reviewer.create')assert.throws(ordinary);else assert.doesNotThrow(ordinary);
}finally{lines.close();process.stdin.destroy();}
