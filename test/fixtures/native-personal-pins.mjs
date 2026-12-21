import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {createMetaChatPinStore} from '../../electron/meta-chat-pins.mjs';

const [mode, directory] = process.argv.slice(2);
const marker=JSON.parse(await readFile(path.join(directory,'../.ordinary-personal-v1.json'),'utf8'));
assert.equal(path.basename(directory),'personal');
assert.equal(marker.purpose,'MuseBench ordinary offline Personal');
const store=createMetaChatPinStore(path.join(directory,'meta-chat-pins.json'));
const owner=handle=>'meta:'+createHash('sha256').update(handle).digest('hex');
const alpha=owner('fixture_alpha'),beta=owner('fixture_beta');
const row={title:'A café 🎵',label:'First pinned chat',path:'/conversation/fixture-one'};
const other={title:'Other owner',label:'Second fixture account',path:null};
const edge={title:'z'.repeat(239)+'🎵',label:'UTF-16 slice boundary',path:null};
if(mode==='seed'){
 await store.write(alpha,[row,edge]);await store.write(beta,[other,edge]);
}else if(mode==='verify'){
 const owned=await store.read(alpha);
 const truncated={...edge,title:edge.title.slice(0,240)};
 assert.equal(truncated.title.charCodeAt(239),0xd83c);
 assert.deepEqual(owned.map(({title,label,path})=>({title,label,path})),[truncated,{title:'Rust pin',label:'Saved locally',path:'/c/fixture-two'}]);
 assert.deepEqual((await store.read(beta)).map(({title,label,path})=>({title,label,path})),[other,truncated]);
}else{throw Error('Unknown fixture step.');}
