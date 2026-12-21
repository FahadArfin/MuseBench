// Original protocol-2 request builder and the controller's original MCP row
// projection, communicating with the retained Rust peer over this test pipe.
import assert from 'node:assert/strict';
import {createInterface} from 'node:readline';
import {createOrdinaryCodeRequest, ORDINARY_CODE_METHODS} from '../../src/shared/native-ordinary-code-protocol.mjs';
import {projectMcpInventory} from '../../src/runtime/mcp-inventory.mjs';
import {createRetainedCodeReader} from '../../src/shared/native-retained-code-reader.mjs';

const [generation,taskId,sessionId] = process.argv.slice(2);
const lines = createInterface({input:process.stdin,terminal:false});
const responses = lines[Symbol.asyncIterator]();
async function exchange(wire) {
    process.stdout.write(JSON.stringify(wire)+'\n');
    const {value,done} = await responses.next();
    assert.equal(done,false);
    const reply = JSON.parse(value);
    assert.deepEqual([reply.protocol,reply.kind,reply.generation,reply.requestId,reply.method],[2,'response',generation,wire.requestId,wire.method]);
    return reply;
}
try {
    const reader = createRetainedCodeReader({generation,exchange});
    const before = createOrdinaryCodeRequest({generation,requestId:'early',method:'code.mcp.read',params:{taskId,sessionId},expectedScope:'ordinary-code-v1'});
    assert.equal((await exchange(before)).error.code,'unavailable');
    const hello = await reader.hello();
    assert.equal(hello.generation,generation);
    assert.deepEqual(hello.methods,['hello','code.mcp.read']);
    assert.deepEqual(hello.methods,hello.capabilities.methods);
    assert.deepEqual(Object.keys(hello.capabilities.availability).sort(),[...ORDINARY_CODE_METHODS].sort());
    assert.deepEqual(Object.entries(hello.capabilities.availability).filter(([,s])=>s.available).map(([m])=>m).sort(),[...hello.methods].sort());
    assert.equal(hello.capabilities.scope,'ordinary-code-v1');
    assert.equal(hello.capabilities.transport,'msp');
    assert.equal(hello.capabilities.msp,true);
    assert.equal(hello.capabilities.appTools,false);
    const outside = createOrdinaryCodeRequest({generation,requestId:'outside',method:'code.discovery.inspect',params:{taskId},expectedScope:'ordinary-code-v1'});
    assert.equal((await exchange(outside)).error.code,'unavailable');
    await assert.rejects(reader.readMcpServers({taskId:'wrong-task',sessionId}),{code:'stale'});
    await assert.rejects(reader.readMcpServers({taskId,sessionId:'wrong-session'}),{code:'stale'});
    const result = await reader.readMcpServers({taskId,sessionId});
    const expected = projectMcpInventory({servers:[{name:'musebench_web',source:'session',transport:'stdio',oauth:'notSupported',private:'secret'}]},sessionId);
    assert.equal(result.readAt,new Date(result.readAt).toISOString());
    assert.deepEqual(result,{...expected,readAt:result.readAt});
} finally { lines.close(); process.stdin.unref(); }
