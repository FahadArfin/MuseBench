// Fixed source recipe only. Runtime phase, timing, input and acceptance remain unavailable.
import {createHash} from 'node:crypto';

const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
export const CODE_SOURCE_POLICY=freeze({
 schemaVersion:1,
 id:'code-source-v3-guard4-cadence250-policy-1',
 measurementContractId:'continuation-measurement-v3-contract-2',
 baseCorpusHashes:{messages:'29cd0b7a10338b3fc636540b9eebc39bcfa015c2dd25bb1ffa6789ed97a64bd6',streams:'77689f04f929c002d889638fe190334ddf91a5681066e10c1355505021a76c6b'},
 streamIds:['fixture-stream-0','fixture-stream-1','fixture-stream-2','fixture-stream-3'],
 recipe:{
  baseEventsPerStream:1200,tailEventsPerStream:40,eventIntervalMs:100,streamStaggerMs:17,tailStartMs:120000,
  tailTextTemplate:'\nV3 guard stream {stream} chunk {index} 🧭\n',
  tailSha256:'a36fdeb6972a9b41f2b08f6a2c6dc16521f10b0bbaefff09ef3c529bf6be34fa',
  combinedStreamSha256:['f7a4f7a0343e6ca0729fc261434c8683eb17fe3bd28771a15a0b300460c6994e','4cb45a8fad9f8efdee909a97a880cb0e7cb57a6577935e9849cf92d26cc89519','acfdc03baa250d9a7458df6cf1f4fc527cd602ec91040cf8c9b985639bef69d9','d4c1ac5b18b6018f70eb5321a51230c66687b1ad027e69bd3c9832fd93794f66'],
  combinedStreamsSha256:'b32955ab52780ce9151926a3a1670810d0bddc892c6c75cb12ffc996340edcc2',
 },
 sourceDurationByUiMs:{30000:34000,120000:124000},
 limits:{maxProgressGapMs:250,uiStartedByMs:2000,uiEndAllowanceMs:3000,phaseObservationAllowanceMs:5000,closeDrainMs:5000},
 requirements:{causalIntervalContainment:true,exclusiveSourceOwner:true,activeAfterAllFourBodies:true,oneShotSourceOrigin:true,noCatchUpAfterMissedGap:true},
 execution:{enabled:false,scope:'source-recipe-only'},
});
export const CODE_SOURCE_POLICY_SHA256=hash(JSON.stringify(CODE_SOURCE_POLICY));

// Input is the already owned legacy corpus, never a caller-provided schedule.
export function createCodeSourceSchedule(base){
 const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
 if(!Array.isArray(base)||base.length!==4||base.some((stream,i)=>!exact(stream,['id','events'])||stream.id!=='chat-'+i||!Array.isArray(stream.events)||stream.events.length!==1200||stream.events.some((event,n)=>!exact(event,['atMs','text'])||event.atMs!==n*100+i*17||typeof event.text!=='string'||event.text.length>2048)))throw Error('Invalid bounded frozen source corpus.');
 if(hash(JSON.stringify(base)+'\n')!==CODE_SOURCE_POLICY.baseCorpusHashes.streams)throw Error('Frozen source corpus hash mismatch.');
 const tails=base.map((stream,i)=>({id:stream.id,events:Array.from({length:40},(_,n)=>({atMs:120000+n*100+i*17,text:`\nV3 guard stream ${i} chunk ${n} 🧭\n`}))}));
 if(hash(JSON.stringify(tails)+'\n')!==CODE_SOURCE_POLICY.recipe.tailSha256)throw Error('Fixed source tail hash mismatch.');
 const result=base.map((stream,i)=>({id:stream.id,events:[...stream.events.map(event=>({...event})),...tails[i].events]}));
 if(hash(JSON.stringify(result)+'\n')!==CODE_SOURCE_POLICY.recipe.combinedStreamsSha256||result.some((stream,i)=>hash(JSON.stringify(stream)+'\n')!==CODE_SOURCE_POLICY.recipe.combinedStreamSha256[i]))throw Error('Fixed combined source hash mismatch.');
 return freeze(result);
}
