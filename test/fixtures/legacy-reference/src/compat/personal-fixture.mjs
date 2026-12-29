// Host-only offline origin aliases. This never changes production policy.
import * as policy from '../../electron/personal-policy.mjs';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
export function createPersonalFixtureMap({enabled,origins}={}) {
 if(enabled!==true||!origins||Object.keys(origins).length!==3)throw Error('Explicit Personal fixture required');
 const expected=['https://muse.ai','https://www.meta.ai','https://auth.meta.com'];
 const entries=Object.entries(origins);
 if(entries.some(([source,target])=>!expected.includes(source)||!/^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}$/.test(target)||Number(target.split(':').at(-1))>65535)||new Set(Object.values(origins)).size!==3)throw Error('Invalid Personal fixture map');
 function translate(value,reverse){
  if(typeof value!=='string'||/[\\\u0000-\u0020]/.test(value))return null;
  try{const url=new URL(value);if(url.username||url.password)return null;const entry=entries.find(([source,target])=>url.origin===(reverse?target:source));return entry?(reverse?entry[0]:entry[1])+url.pathname+url.search+url.hash:null;}catch{return null;}
 }
 return Object.freeze({origins:Object.freeze({...origins}),toNative:value=>policy.allowedPersonalAccountURL(value)?translate(value,false):null,toSource:value=>translate(value,true)});
}
// Every listener is literal loopback with an OS-selected port; no caller URLs,
// filesystem paths, redirect destinations or remote fetches are accepted.
export async function startPersonalFixture({enabled}={}){
 if(enabled!==true)throw Error('Explicit Personal fixture required');
 const files=await Promise.all(['personal-native-chat.html','personal-native-collections.html','personal-runtime-meta.html'].map(name=>readFile(new URL(`../../scripts/fixtures/${name}`,import.meta.url),'utf8')));
 const sourceHashes=Object.freeze(Object.fromEntries(['bot','ideas','chat'].map((key,index)=>[key,createHash('sha256').update(files[index]).digest('hex')])));
 const servers=[];const origins={};
 try{
  for(const source of ['https://muse.ai','https://www.meta.ai','https://auth.meta.com']){
   const server=createServer((req,res)=>{
    const route=new URL(req.url,'http://127.0.0.1').pathname;
    res.setHeader('Content-Security-Policy',"default-src 'self' data:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'none'; frame-src 'none'");res.setHeader('Cache-Control','no-store');res.setHeader('Content-Type','text/html; charset=utf-8');
    const controls=`<section style="position:fixed;bottom:0;right:0;z-index:99999;background:white;color:black;padding:6px"><label>Offline upload<input type="file" id="personal-upload"></label><output id="personal-upload-result"></output><button onclick="window.open('${origins['https://auth.meta.com']??''}/')">Synthetic account popup</button><a href="/download" download>Denied download</a></section><script>document.querySelector('#personal-upload').onchange=async e=>{const f=e.target.files[0];const digest=f?await crypto.subtle.digest('SHA-256',await f.arrayBuffer()):null;document.querySelector('#personal-upload-result').textContent=f?JSON.stringify({name:f.name,bytes:f.size,sha256:Array.from(new Uint8Array(digest),v=>v.toString(16).padStart(2,'0')).join('')}):'';};</script>`;
    const html=source==='https://auth.meta.com'?'<html><body>Offline synthetic account. No credentials.<button onclick="document.cookie=\'personalFixtureAccount=fixture_beta; SameSite=Strict; path=/\';window.close()">Switch synthetic account and close</button><button onclick="window.close()">Close</button></body></html>':source==='https://muse.ai'?(route.startsWith('/ideas')||route.startsWith('/goals')?files[1]:files[0]):files[2];
    const sourceHash=source==='https://auth.meta.com'?createHash('sha256').update(html).digest('hex'):source==='https://muse.ai'?(route.startsWith('/ideas')||route.startsWith('/goals')?sourceHashes.ideas:sourceHashes.bot):sourceHashes.chat;
    res.end(html.replace('</head>',`<meta name="musebench-fixture-source-sha256" content="${sourceHash}"></head>`).replace('</body>',controls+'</body>'));
   });
   await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve);});servers.push(server);origins[source]=`http://127.0.0.1:${server.address().port}`;
  }
  const map=createPersonalFixtureMap({enabled:true,origins});return Object.freeze({map,sourceHashes,close:()=>Promise.all(servers.map(server=>new Promise(resolve=>server.close(resolve))))});
 }catch(error){for(const server of servers)server.close();throw error;}
}
