import {mkdir,readFile,writeFile,readdir,realpath} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {pathToFileURL} from 'node:url';
import {FIXTURE_MARKER,fixtureMarker,fixturePath,noFixtureLinks} from '../electron/rust-migration-fixture.mjs';
export {fixturePath};
const execute=promisify(execFile);
export const sha256=bytes=>createHash('sha256').update(bytes).digest('hex');
export async function createPilotFixtures({root,seed=20261105}){
 if(typeof root!=='string'||!path.isAbsolute(root)||!Number.isSafeInteger(seed))throw Error('Absolute fixture root and integer seed required.');
 await noFixtureLinks(root);await mkdir(root,{recursive:true});root=await realpath(root);
 const entries=await readdir(root);
 if(entries.length){await fixturePath(root,'');const prior=JSON.parse(await readFile(path.join(root,FIXTURE_MARKER),'utf8'));if(prior.seed!==seed)throw Error('Refusing to change the seed of an existing fixture root.');}
 else await writeFile(path.join(root,FIXTURE_MARKER),JSON.stringify({...fixtureMarker,seed}),{flag:'wx'});
 let rng=seed>>>0;const random=()=>{rng=(Math.imul(rng,1664525)+1013904223)>>>0;return rng/2**32;};
 const at=index=>new Date(Date.UTC(2026,10,5)+index*1000).toISOString();
 const variants=['A short reproducible paragraph.','```typescript\nconst route = "🧭";\nconsole.log(route);\n```','| Heading | Value |\n| --- | --- |\n| Table | deterministic |','[Fixture link](https://example.invalid/offline) — 你好，世界 · مرحبا بالعالم · 🧭'];
 const messages=Array.from({length:10000},(_,i)=>({id:`message-${String(i).padStart(5,'0')}`,role:i%2?'assistant':'user',at:at(i),text:`Message ${i}\n\n${variants[i%4]}\n\n${'Variable height paragraph with Unicode é. '.repeat(1+Math.floor(random()*28))}`}));
 const streams=Array.from({length:4},(_,i)=>({id:`chat-${i}`,events:Array.from({length:1200},(_,n)=>({atMs:n*100+i*17,text:n%25===0?`\n\n${variants[(n/25+i)%4|0]}\n`:`${i}:${n} 🧭 `}))}));
 const work=Array.from({length:1000},(_,i)=>({id:`work-${i}`,title:`Synthetic artifact ${i}`,kind:['document','slides','design','video'][i%4],revision:1,updatedAt:at(i)}));
 const finance=Array.from({length:25000},(_,i)=>({id:`transaction-${i}`,accountId:`account-${i%4}`,date:new Date(Date.UTC(2026,0,1)+i%300*86400000).toISOString().slice(0,10),merchant:`Synthetic transaction ${i}`,amountMinor:Math.floor(random()*250000)*(i%5===0?-1:1),currency:'USD',category:i%5===0?'Salary':['Groceries','Dining','Transport','Housing'][i%4],flow:i%5===0?'income':'expense',pending:false,source:'synthetic'}));
 const paths={messages:'corpus/messages.json',streams:'corpus/streams.json',work:'corpus/work.json',finance:'corpus/finance.json'};const corpusHashes={};
 await mkdir(await fixturePath(root,'corpus'),{recursive:true});await mkdir(await fixturePath(root,'project'),{recursive:true});await mkdir(await fixturePath(root,'profiles'),{recursive:true});
 for(const [key,content]of Object.entries({messages,streams,work,finance})){const bytes=JSON.stringify(content)+'\n';corpusHashes[key]=sha256(bytes);await writeFile(await fixturePath(root,paths[key]),bytes);}
 await writeFile(await fixturePath(root,'project/README.md'),'# Synthetic migration benchmark\nNo real account, provider, or user files.\n');
 const manifest={schemaVersion:1,seed,root,corpusHashes,paths,capabilities:{code:true,controllerStore:'baseline runner seeds actual-controller SQLite with 10000 history messages; corpus generator alone does not seed a profile',loadedHistory:'600-message presentation overlay via shipped state publisher/preload',simulatedStreams:'four presentation rows at 100ms publications; no controller runtime sessions',realProviders:false,remoteWebviews:false,workLibrary:'corpus-only',finance:'corpus-only'},workloads:{messages:10000,loadedHistory:600,streams:4,work:1000,finance:25000}};
 await writeFile(await fixturePath(root,'manifest.json'),JSON.stringify(manifest,null,2)+'\n');return manifest;
}
export async function readProcessSnapshot(){
 if(process.platform!=='win32')throw Error('Whole-tree private-byte accounting currently requires Windows CIM; unsupported platforms are not reported as zero.');
 const script="Get-CimInstance Win32_Process | ForEach-Object { [pscustomobject]@{pid=[int]$_.ProcessId;parentPid=[int]$_.ParentProcessId;startedAt=$_.CreationDate.ToUniversalTime().ToString('o');name=$_.Name;privateBytes=[double]$_.PrivatePageCount;workingSetBytes=[double]$_.WorkingSetSize;cpuMs=([double]$_.KernelModeTime+[double]$_.UserModeTime)/10000} } | ConvertTo-Json -Compress";
 const {stdout}=await execute('powershell.exe',['-NoProfile','-NonInteractive','-Command',script],{maxBuffer:16*1024*1024,windowsHide:true});
 const rows=JSON.parse(stdout);if(!Array.isArray(rows))throw Error('CIM process snapshot missing.');return rows;
}
export function accountProcessTree(snapshot,root){
 if(!snapshot.some(p=>p.pid===root.pid&&p.startedAt===root.startedAt))throw Error('Root process identity missing or PID reused.');
 const included=new Map([[root.pid,snapshot.find(p=>p.pid===root.pid&&p.startedAt===root.startedAt)]]);let changed=true;
 while(changed){changed=false;for(const process of snapshot){const parent=included.get(process.parentPid);if(!included.has(process.pid)&&parent&&Date.parse(process.startedAt)>=Date.parse(parent.startedAt)){included.set(process.pid,process);changed=true;}}}
 const processes=[...included.values()];for(const row of processes)for(const key of ['privateBytes','workingSetBytes','cpuMs'])if(!Number.isFinite(row[key])||row[key]<0)throw Error('Unavailable process metric: '+key);
 return{processes,privateBytes:processes.reduce((n,p)=>n+p.privateBytes,0),workingSetBytes:processes.reduce((n,p)=>n+p.workingSetBytes,0),cpuMs:processes.reduce((n,p)=>n+p.cpuMs,0),scope:'root plus live descendants; exited-between-samples processes are unobserved'};
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href){const manifest=await createPilotFixtures({root:path.resolve(process.argv[2]??'artifacts/rust-migration/fixtures')});console.log(JSON.stringify(manifest,null,2));}
