import assert from 'node:assert/strict';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {createRetainedInputClient} from '../../src/shared/native-retained-code-input.mjs';
import {outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';
import {validateOrdinaryCodeResponse} from '../../src/shared/native-ordinary-code-protocol.mjs';

const [generation,serialized]=process.argv.slice(2);
const params=JSON.parse(serialized),method='code.runtime.input';
const lines=createInterface({input:process.stdin});
const exchange=async message=>{
  const reading=once(lines,'line');process.stdout.write(JSON.stringify(message)+'\n');
  return JSON.parse((await reading)[0]);
};
let n=0;
const id=()=>params.userInputId+'-frame-'+(++n);
const client=createRetainedInputClient({generation,params,requestId:id,exchange});
try{
  await assert.rejects(client.submit());await client.hello();
  const wire=(m,p)=>({protocol:2,generation,kind:'request',requestId:id(),method:m,params:p});
  for(const changed of [{...params,revision:params.revision+1},{...params,operation:'engage',answers:[]}]){
    const received=await exchange(wire(method,changed));
    assert.equal(received.result.outcome,'rejected');
  }
  const submitted=await client.submit();
  await assert.rejects(client.submit());
  const original=await exchange({fixture:'read-saved-receipt'});
  const outcome=outcomeForBoundCode({method,params},{runtime:{}},{projects:[],task:{id:params.taskId},runtime:{inputResponse:original}});
  assert.equal(submitted.outcome,outcome.outcome);
  if(params.userInputId!=='question-lost'){
    assert.equal(submitted.outcome,'applied');assert.deepEqual(submitted.value,outcome.value);
    const frame={protocol:2,generation,kind:'response',requestId:submitted.operationId,method,result:submitted};
    assert.throws(()=>validateOrdinaryCodeResponse(frame,generation,'ordinary-code-v1'));
  }else assert.equal(submitted.outcome,'unknown');
}finally{lines.close();process.stdin.destroy();}
