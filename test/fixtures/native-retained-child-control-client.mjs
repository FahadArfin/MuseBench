import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {createRetainedChildControlClient} from '../../src/shared/native-retained-child-control.mjs';
import {createBoundCodeOperation,outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';

const [generation,action,encoded]=process.argv.slice(2);
const params=JSON.parse(encoded),method='code.child.'+({sendMessage:'send',followupTask:'followup'}[action]??action);
const lines=createInterface({input:process.stdin});
const exchange=async message=>{
  const received=once(lines,'line');process.stdout.write(JSON.stringify(message)+'\n');
  return JSON.parse((await received)[0]);
};
let n=0;
const id=()=>action+'-'+(params.body==='lose this receipt'?'lost':'verified')+'-request-'+(++n);
const client=createRetainedChildControlClient({generation,params,action,exchange,requestId:id});
try{
  await assert.rejects(client.submit());await client.hello();
  const wire=(m,p)=>({protocol:2,generation,kind:'request',requestId:id(),method:m,params:p});
  const {body,childId,attempt,...base}=params;
  const crossed=await exchange(wire(action==='stop'?'code.child.close':'code.child.stop',base));
  assert.equal(crossed.error.code,'unavailable');
  const changed=body!==undefined?{...params,body:'A different request'}:attempt!==undefined?{...params,attempt:attempt+1}:{...params,revision:params.revision+1};
  const stale=await exchange(wire(method,changed));
  assert.equal(stale.result.outcome,'rejected');
  const result=await client.submit();await assert.rejects(client.submit());
  const row=await exchange({fixture:'read-saved-receipt'});
  const operation=createBoundCodeOperation({operationId:result.operationId,method,params},{capabilities:['code.fixture.runtime']});
  const original=outcomeForBoundCode(operation,{task:{childControlReceipts:[]}},{projects:[],task:{id:params.taskId,childControlReceipts:[row]}});
  assert.equal(result.outcome,original.outcome);
  if(params.body==='lose this receipt'){assert.equal(result.outcome,'unknown');assert.equal(row.status,'unknown');}
  else{assert.equal(result.outcome,'applied');assert.deepEqual(result.value,original.value);}
  if(body!==undefined)assert.equal(row.body,body);
  assert.throws(()=>validateOrdinaryCodeResponse({protocol:2,generation,kind:'response',requestId:result.operationId,method,result},generation,'ordinary-code-v1'));
}finally{lines.close();process.stdin.destroy();}
