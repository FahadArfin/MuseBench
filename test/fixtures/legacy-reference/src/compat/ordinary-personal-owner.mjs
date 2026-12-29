// Private ordinary source owner for the existing offline Personal fixture.
// The native actor first retains the fixed ordinary Personal directory lease.
import path from 'node:path';
import {lstat,realpath} from 'node:fs/promises';
import {createOrdinaryPersonalPins} from './ordinary-personal-pins.mjs';
import {startPersonalFixture} from './personal-fixture.mjs';
import {createPersonalHostEndpoint} from './personal-host-endpoint.mjs';
const same=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
export async function inspectOrdinaryPersonal({dataDir,assertCurrent}){
 await assertCurrent();const directory=path.join(dataDir,'personal'),st=await lstat(directory),canonical=await realpath(directory);
 if(!st.isDirectory()||st.isSymbolicLink()||!same(canonical,directory))throw Error('Personal owner unavailable.');
 await assertCurrent();return {directory,dev:st.dev,ino:st.ino};
}
export async function openOrdinaryPersonal({dataDir,generation,assertCurrent,send,budget,onFatal,namespace}){
 const identity=await inspectOrdinaryPersonal({dataDir,assertCurrent});let unknown=false,closed=false;
 const current=async()=>{if(closed||unknown)throw Error('Personal owner unavailable.');const d=await inspectOrdinaryPersonal({dataDir,assertCurrent});if(d.dev!==identity.dev||d.ino!==identity.ino||!same(d.directory,identity.directory))throw Error('Personal owner changed.');await assertCurrent();};
 const pins=createOrdinaryPersonalPins({generation,namespace,send,budget});
 const metaPinStore={async read(owner){await current();const rows=await pins.read(owner);await current();return rows;},async write(owner,rows,review){await current();try{await pins.write(owner,rows,review);await current();}catch(e){if(e?.code!=='stale')unknown=true;throw e;}}};
 const fixture=await startPersonalFixture({enabled:true});let endpoint;
 try{await current();endpoint=createPersonalHostEndpoint({generation,windowId:'ordinary-personal',send,budget,onFatal,namespace,fixture,metaPinStore});}catch(error){await fixture.close();throw error;}
 return Object.freeze({accept:frame=>frame?.kind==='ordinary-personal-pins-result'?pins.accept(frame):endpoint.accept(frame),async request(frame){if(frame.method!=='close')await current();return endpoint.request(frame);},disconnect(){pins.close();endpoint.disconnect();},async close(){try{const result=await endpoint.lifecycle.close();if(!result.confirmed||!result.persisted||result.dirty||result.unknown)throw Error('Personal close unresolved.');}finally{closed=true;pins.close();await fixture.close();}}});
}
