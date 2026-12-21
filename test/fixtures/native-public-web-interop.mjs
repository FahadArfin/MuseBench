// Compare the exact packaged helper's public responses with the existing MuseBench
// web server. All tool calls here fail local URL/address validation before DNS or I/O.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const [binary]=process.argv.slice(2);
if(!binary||!path.isAbsolute(binary))throw Error('An absolute path to the packaged native executable is required.');
const web=fileURLToPath(new URL('../../src/runtime/public-web-mcp.mjs',import.meta.url));
const frame=(id,method,params)=>JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n';
const cases=[
 frame('a','tools/list',{}),
 frame(0,'initialize',{protocolVersion:'2025-11-25',clientInfo:{name:'offline-check',version:'1'}}),
 frame('list','tools/list',{_meta:{}}),
 frame('private','tools/call',{name:'read_web_page',arguments:{url:'http://2130706433/'}}),
 frame(8,'tools/call',{name:'read_web_page',arguments:{url:'https://person:private@example.org'}}),
 frame('other','tools/call',{name:'web_search',arguments:{url:'https://example.org/'}}),
 frame(9,'tools/call',{name:'read_web_page',arguments:{url:'file:///private'}}),
];
async function check(exe,args){
 const child=spawn(exe,args,{stdio:['pipe','pipe','pipe'],windowsHide:true});
 const done=once(child,'close');const timer=setTimeout(()=>child.kill(),15000);let stdout='',stderr='';
 child.stdout.setEncoding('utf8').on('data',s=>stdout+=s);
 child.stderr.setEncoding('utf8').on('data',s=>stderr+=s);
 try{child.stdin.end(cases.join(''));const[code,signal]=await done;assert.equal(code,0,'Helper exit '+signal+' '+stderr);
  assert.equal(stderr,'');return stdout.trim().split('\n').map(s=>JSON.parse(s));}
 finally{clearTimeout(timer);if(child.exitCode===null&&!child.signalCode)child.kill();}
}
const source=await check(process.execPath,[web]);
const native=await check(binary,['--native-public-web-stdio']);
assert.deepEqual(native,source);
assert.equal(native.length,cases.length);
assert.equal(native[2].result.tools[0].name,'read_web_page');assert.equal(native[3].result.isError,true);
assert.ok(!JSON.stringify(native).includes('person:private'));
console.log(JSON.stringify({helper:'native-public-web-stdio',responses:native.length,tool:native[2].result.tools[0].name,sourceMatched:true,networkRequests:0}));
