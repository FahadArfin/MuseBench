// Drive only the application's original Java pairing classes over loopback. The one-use link stays on stdin.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {readFile,mkdtemp} from 'node:fs/promises';
import path from 'node:path';
import tls from 'node:tls';
import {tmpdir,homedir} from 'node:os';
import {fileURLToPath} from 'node:url';

const [device,mode='pair']=process.argv.slice(2);
assert(['Fixture Phone','Fixture Tablet'].includes(device)&&['pair','denied','changed'].includes(mode));
const input=[];for await(const chunk of process.stdin)input.push(chunk);
const link=Buffer.concat(input).toString('utf8').trim();
assert(link.length<8192&&link.startsWith('musebench://pair?data='));
const payload=JSON.parse(Buffer.from(link.slice('musebench://pair?data='.length),'base64url'));
assert.equal(new URL(payload.url).hostname,'127.0.0.1');
const root=fileURLToPath(new URL('../../',import.meta.url));
const jar=process.env.MUSEBENCH_TEST_ANDROID_JSON_JAR??path.join(homedir(),'.gradle','caches','modules-2','files-2.1','org.json','json','20240303','ebb88e8fb5122b7506d5cf1d69f1ccdb790d22a','json-20240303.jar');
const digest=x=>createHash('sha256').update(x).digest('hex');
assert.equal(digest(await readFile(jar)),'3cf6cd6892e32e2b4c1c39e0f52f5248a2f5b37646fdfbb79a66b46b618414ed');
const classes=await mkdtemp(path.join(tmpdir(),'musebench-original-mobile-classes-'));
const sources=['PairingInfo.java','PinnedClient.java'].map(n=>path.join(root,'mobile','android','app','src','main','java','io','github','fahadarfin','musebench',n));
const compile=spawnSync('javac',['-encoding','UTF-8','-cp',jar,'-d',classes,...sources,path.join(root,'test','fixtures','MobilePairingProbe.java')],{encoding:'utf8',windowsHide:true,timeout:20000});
assert.equal(compile.status,0,'Compiling original Android pairing sources failed');
const read=spawnSync('java',['-cp',classes+path.delimiter+jar,'io.github.fahadarfin.musebench.MobilePairingProbe',device,mode],{input:link+'\n',encoding:'utf8',windowsHide:true,timeout:24000});
assert.equal(read.status,0,'Original Android pairing check failed ('+(read.stderr.match(/unexpected known rejection: [A-Za-z0-9 ./]{1,110}/)?.[0]??read.stderr.match(/(?:AssertionError|IllegalArgumentException|SSLHandshakeException|IOException|JSONException|ConnectException|SocketTimeoutException|SocketException)/)?.[0]??'Java error')+')');
const origin=new URL(payload.url);
const denied=await new Promise((resolve,reject)=>{
  const socket=tls.connect({host:'127.0.0.1',port:Number(origin.port),rejectUnauthorized:false,minVersion:'TLSv1.2'});
  const chunks=[];let n=0;socket.setTimeout(8000,()=>socket.destroy(Error('Local pairing fixture timed out')));
  socket.on('error',reject);
  socket.once('secureConnect',()=>{
    if(digest(socket.getPeerCertificate().raw)!==payload.fingerprint){socket.destroy(Error('Unexpected local certificate'));return;}
    const body=JSON.stringify({name:device});
    socket.write('POST /v1/pair HTTP/1.1\r\nHost: '+origin.host+'\r\nContent-Type: application/json\r\nAuthorization: Bearer '+payload.secret+'\r\nContent-Length: '+Buffer.byteLength(body)+'\r\nConnection: close\r\n\r\n'+body);
  });
  socket.on('data',b=>{n+=b.length;if(n>8192){socket.destroy(Error('Oversized pairing response'));return;}chunks.push(b);});
  socket.once('end',()=>{const [head,body]=Buffer.concat(chunks).toString('utf8').split('\r\n\r\n');if(!body){reject(Error('Missing local HTTP rejection'));return;}
    try{resolve({status:Number(head.split(' ')[1]),reason:JSON.parse(body).error});}catch{reject(Error('Malformed local HTTP rejection'));}
  });
});
assert.equal(denied.status,mode==='changed'?409:401);
assert.equal(denied.reason,mode==='changed'?'The paired device list changed. Review it and try again.':'Pairing expired or already used.');
process.stdout.write(JSON.stringify(JSON.parse(read.stdout)));
