// Run the original Windows update provider and MuseBench controller against a local fixture feed.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { mkdtemp } from 'node:fs/promises';
import { createServer, request } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { createAppUpdates } from '../../electron/app-updates.mjs';

const require = createRequire(import.meta.url);
const { NsisUpdater } = require('electron-updater');
const { HttpExecutor } = require('builder-util-runtime');
const root = await mkdtemp(path.join(tmpdir(),'musebench-local-feed-'));
const original = spawnSync(process.execPath,[fileURLToPath(new URL('native-update-original.mjs',import.meta.url))],{encoding:'utf8',timeout:20000,windowsHide:true});
assert.equal(original.status,0,original.stderr);
const {latest,native,release,payload,sha256:payloadSha256}=JSON.parse(original.stdout);
const files = new Map([['/release-manifest.json',release],['/latest.yml',latest],['/native-manifest.json',native],['/MuseBench-Native-Experimental-Setup-0.3.0.exe',payload]]);
const requests = [];
const server=createServer((req,res)=>{
    const target=new URL(req.url,'http://127.0.0.1').pathname;
    const content=files.get(target);
    requests.push(target);
    if(req.method!=='GET' || !content){res.writeHead(404,{'Content-Length':0});res.end();return;}
    res.writeHead(200,{'Content-Length':Buffer.byteLength(content),'Content-Type':target.endsWith('yml')?'text/yaml':'application/json'});
    res.end(content);
});
await new Promise((resolve,reject)=>server.once('error',reject).listen(0,'127.0.0.1',resolve));
const port=server.address().port;

class LoopbackExecutor extends HttpExecutor {
    createRequest(options, callback){
        assert.equal(options.protocol,'http:');
        assert.equal(options.hostname,'127.0.0.1');
        assert.equal(Number(options.port),port);
        assert.equal(new URL(options.path,'http://127.0.0.1').pathname,'/latest.yml');
        return request(options,callback);
    }
}
async function checkOriginal(version){
    const updater=new NsisUpdater(null,{version,isPackaged:true,userDataPath:root,baseCachePath:root,whenReady:async()=>{}});
    updater.httpExecutor=new LoopbackExecutor();
    updater.setFeedURL({provider:'generic',url:'http://127.0.0.1:'+port});
    const app=createAppUpdates({updater,version,enabled:true,isBusy:()=>false,prepareInstall:async()=>{throw Error('Fixture cannot install');}});
    try{
        const state=await app.dispatch('check');
        assert(['available','current'].includes(state.status),state.error);
        return {status:state.status,availableVersion:state.availableVersion};
    }finally{app.close();}
}
try{
    const results={};
    for(const version of ['0.1.0','0.3.0','0.4.0'])results[version]=await checkOriginal(version);
    assert.deepEqual(requests,['/latest.yml','/latest.yml','/latest.yml']);
    requests.length=0;
    console.log(JSON.stringify({port,payloadSha256,pin:createHash('sha256').update(release).digest('hex'),results}));
    process.stdin.resume();
    await new Promise(resolve=>process.stdin.on('end',resolve));
    console.log(JSON.stringify({requests}));
}finally{
    server.closeAllConnections();
    await new Promise(resolve=>server.close(resolve));
}
