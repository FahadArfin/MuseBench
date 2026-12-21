// Test-only adapter strips libtest's banner; MCP traffic still uses real pipes.
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
const [exe,profile]=process.argv.slice(2);
const child=spawn(exe,['--exact','native_control_stdio::tests::companion_fixture_child','--nocapture'],{
  windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,MUSEBENCH_TEST_CONTROL_CHILD:profile}
});
process.stdin.pipe(child.stdin);
createInterface({input:child.stdout}).on('line',line=>{try{const start=line.indexOf('{"jsonrpc"');if(start<0)return;const frame=line.slice(start);const value=JSON.parse(frame);if(value.jsonrpc==='2.0')process.stdout.write(frame+'\n');}catch{}});
child.stderr.on('data',()=>{});
child.on('exit',code=>{process.exitCode=code??1;});
process.stdin.on('end',()=>child.stdin.end());
