// A disposable parent exits while the test owner deliberately retains stdin.
import {spawn} from 'node:child_process';
const [exe,profile]=process.argv.slice(2);
const child=spawn(exe,['--exact','native_control_stdio::tests::companion_fixture_child','--nocapture'],{
  windowsHide:true,stdio:['inherit','inherit','inherit'],env:{...process.env,MUSEBENCH_TEST_CONTROL_CHILD:profile}
});
process.stderr.write(`fixture-child:${child.pid}\n`);
setTimeout(()=>process.exit(0),1200);
