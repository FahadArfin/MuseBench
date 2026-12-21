// Original MCP SDK against the native companion over real stdio pipes.
// The caller supplies a disposable native profile with an enabled fixture grant.
import assert from 'node:assert/strict';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StdioClientTransport} from '@modelcontextprotocol/sdk/client/stdio.js';
import {NATIVE_TOOLS} from '../../src/shared/native-control.mjs';
import {fileURLToPath} from 'node:url';

const [exe,profile,expectCapture,mode]=process.argv.slice(2);
assert.ok(exe&&profile);
const watchdog=setTimeout(()=>{process.stderr.write('Native SDK fixture timed out.\n');process.exit(2);},20000);
watchdog.unref();
const wrapper=mode==='test-wrapper';
const transport=new StdioClientTransport({command:wrapper?process.execPath:exe,
  args:wrapper?[fileURLToPath(new URL('./native-control-sdk-test-wrapper.mjs',import.meta.url)),exe,profile]:['--native-app-control-stdio','--data-dir',profile],stderr:'pipe',env:{...process.env}});
const client=new Client({name:'musebench-native-control-fixture',version:'1.0.0'});
await client.connect(transport);
try{
  const listed=await client.listTools();
  assert.deepEqual(listed.tools,NATIVE_TOOLS);
  if(expectCapture==='revoked'){
    const result=await client.callTool({name:'app_status',arguments:{}});assert.equal(result.isError,true);
    console.log(JSON.stringify({initialized:true,tools:listed.tools.length,revoked:true}));
  }else{
  for(const name of ['app_status','inspect_ui']){
    const result=await client.callTool({name,arguments:{}});
    assert.notEqual(result.isError,true);assert.ok(result.content.some(c=>c.type==='text'));
  }
  const invalid=await client.callTool({name:'read_chat',arguments:{taskId:'fixture',extra:'do-not-echo'}});
  assert.equal(invalid.isError,true);assert.ok(!JSON.stringify(invalid).includes('do-not-echo'));
  const capture=await client.callTool({name:'screenshot',arguments:{}});
  if(expectCapture==='capture')assert.ok(capture.content.some(c=>c.type==='image'&&c.mimeType==='image/jpeg'&&c.data));
  else {assert.equal(capture.isError,true);assert.equal(capture.content[0].text,'The local request was not accepted.');}
  console.log(JSON.stringify({initialized:true,tools:listed.tools.length,status:true,inspect:true,capture:expectCapture==='capture'?'image':'denied'}));
  }
}finally{await client.close();clearTimeout(watchdog);}
