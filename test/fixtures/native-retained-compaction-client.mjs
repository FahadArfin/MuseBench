import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedCompactionClient} from '../../src/shared/native-retained-compaction.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';
const [generation,status,encoded]=process.argv.slice(2),params=JSON.parse(encoded),method='code.session.compact';
const lines=createInterface({input:process.stdin});let n=0;
const requestId=()=>'compact-'+status+'-'+(++n);
const exchange=async wire=>{const line=once(lines,'line');process.stdout.write(JSON.stringify(wire)+'\n');return JSON.parse((await line)[0]);};
try{
 const client=createRetainedCompactionClient({generation,params,exchange,requestId});
 await assert.rejects(client.submit());await client.hello();
 const stale=await exchange({protocol:2,generation,kind:'request',requestId:requestId(),method,params:{...params,turnId:'different-turn'}});
 assert.equal(stale.result.outcome,'rejected');
 const r=await client.submit();await assert.rejects(client.submit());
 const saved=await exchange({fixture:'observed-source'});
 const op=createBoundCodeOperation({operationId:r.operationId,method,params},{capabilities:['code.fixture.runtime']});
 const original=outcomeForBoundCode(op,{runtime:{compaction:saved.before}}, {projects:[],task:{id:params.taskId},runtime:{compaction:saved.after}});
 assert.equal(saved.after.status,status);
 if(status==='rejected'){assert.equal(r.outcome,'rejected');assert.equal(original.outcome,'unknown');}
 else{assert.equal(r.outcome,'applied');assert.equal(original.outcome,'applied');assert.deepEqual(r.value,original.value);}
 assert.throws(()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',method,requestId:r.operationId,result:r},generation,'ordinary-code-v1'));
}finally{lines.close();process.stdin.destroy();}
