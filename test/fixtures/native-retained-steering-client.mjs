import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedSteeringClient} from '../../src/shared/native-retained-steering.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';
const [generation,method,expected,encoded]=process.argv.slice(2),params=JSON.parse(encoded);
const lines=createInterface({input:process.stdin});
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
let n=0;const requestId=()=>method+'-'+expected+'-'+(++n);
const frame=(name,p)=>({protocol:2,generation,kind:'request',requestId:requestId(),method:name,params:p});
try{
 const correcting=method==='code.message.steer';
 const client=createRetainedSteeringClient({generation,params,method,exchange,requestId});
 await assert.rejects(client.submit());await client.hello();
 const stale=await exchange(frame(method,{...params,...(correcting?{text:'A different correction'}:{expectedRevision:params.expectedRevision+1})}));
 assert.equal(stale.result.outcome,'rejected');
 const r=await client.submit();await assert.rejects(client.submit());
 assert.equal(r.outcome,expected);
 const saved=await exchange({fixture:'observed-source'});
 const op=createBoundCodeOperation({operationId:r.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(op,{task:saved.before},{projects:[],task:saved.after});
 assert.equal(saved.after.steeringReceipts.at(-1).status,({applied:'accepted',rejected:'rejected',unknown:'unknown'})[expected]);
 if(expected==='applied'){
   assert.deepEqual(r.value,original.value);assert.equal(original.outcome,'applied');
 }else{assert.equal(r.value,undefined);assert.equal(original.outcome,'unknown');}
 assert.throws(()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',method,requestId:r.operationId,result:r},generation,'ordinary-code-v1'));
}finally{lines.close();process.stdin.destroy();}
