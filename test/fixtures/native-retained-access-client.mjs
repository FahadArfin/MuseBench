import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createInterface} from 'node:readline';
import {
  createOrdinaryCodeRequest, ORDINARY_CODE_METHODS, validateOrdinaryCodeResponse,
} from '../../src/shared/native-ordinary-code-protocol.mjs';
import {createBoundCodeOperation, outcomeForBoundCode} from '../../src/controller/native-code-boundary.mjs';

const [generation, encoded, sessionId] = process.argv.slice(2);
const params = JSON.parse(encoded), method = 'code.runtime.access';
const grant = params.fullAccess ? 'code.ordinary.retained.access.v1' : 'code.ordinary.exec.explicit.v1';
const lines = createInterface({input:process.stdin});
let next = 0;
async function exchange(name, p) {
  const requestId = 'access-' + (++next);
  const request = name === 'hello'
    ? {protocol:2,generation,kind:'request',requestId,method:name,params:p}
    : createOrdinaryCodeRequest({generation,requestId,method:name,params:p,expectedScope:'ordinary-code-v1'});
  const line = once(lines,'line');
  process.stdout.write(JSON.stringify(request)+'\n');
  const reply = JSON.parse((await line)[0]);
  assert.equal(reply.requestId, requestId);
  assert.equal(reply.generation, generation);
  assert.equal(reply.method, name);
  if (name !== 'hello') validateOrdinaryCodeResponse(reply,generation,'ordinary-code-v1');
  return reply.result;
}

try {
  const hello = await exchange('hello',{capabilities:[grant]});
  assert.deepEqual(hello.methods,['hello',method]);
  assert.equal(hello.capabilities.grant,grant);
  assert.equal(hello.capabilities.transport,params.fullAccess ? 'msp' : 'exec');
  assert.equal(hello.capabilities.msp,params.fullAccess);
  if (!params.fullAccess) {
    assert.equal(sessionId,generation);
    assert.match(sessionId,/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
  }
  assert.equal(hello.capabilities.credentialMode,'cli-owned');
  assert.equal(hello.capabilities.appTools,false);
  assert.equal(hello.capabilities.publicWebMcp,false);
  assert.ok(ORDINARY_CODE_METHODS.every(m=>hello.capabilities.availability[m].available === hello.methods.includes(m)));
  const stale = await exchange(method,{...params,expected:{selection:'other-selection'}});
  assert.equal(stale.outcome,'rejected');
  assert.equal(stale.error.code,'stale');
  const switchMode = await exchange(method,{...params,fullAccess:!params.fullAccess});
  assert.equal(switchMode.outcome,'rejected');
  assert.match(switchMode.error.message,params.fullAccess ? /fresh native session/ : /restricted connection/);
  const receipt = await exchange(method,params);
  const operation = createBoundCodeOperation({operationId:receipt.operationId,method,params},{capabilities:['code.fixture.runtime']});
  const original = outcomeForBoundCode(operation,{},{projects:[],task:{id:params.taskId},runtime:{sessionId,nativeSessionId:params.fullAccess ? sessionId : null,permissionVerified:true,fullAccess:params.fullAccess}});
  assert.equal(receipt.outcome,'applied');
  assert.equal(original.outcome,'applied');
  assert.deepEqual(receipt.value,original.value);
  assert.deepEqual(receipt.target,params.target);
} finally {
  lines.close();
  process.stdin.destroy();
}
