// Test-only lexical hooks; the guarded source, Code adapter and host are real.
const idle=new URL('../../src/compat/idle-source-session.mjs',import.meta.url).href;
const endpoint=new URL('../../src/compat/history-revision-endpoint.mjs',import.meta.url).href;
const host=new URL('../../src/compat/rust-host.mjs',import.meta.url).href;
const code=new URL('../../src/compat/rust-code-adapter.mjs',import.meta.url).href;
const metadata=new URL('../../src/shared/project-git.mjs',import.meta.url).href;
const fixtureMetadata=new URL('./history-endpoint-project-git.mjs',import.meta.url).href;
export async function resolve(specifier,context,next){const resolved=await next(specifier,context);return resolved.url===metadata?{url:fixtureMetadata,shortCircuit:true}:resolved;}
export async function load(url,context,next){
 const result=await next(url,context);if(![endpoint,host,code,idle].includes(url))return result;
 if(result.format!=='module'||result.source==null)throw Error('History fixture source unavailable.');
 let extra,source=String(result.source);
 if(url===idle){
  source=source.replace('()=>Math.floor(performance.now())','()=>idleFixtureClock??Math.floor(performance.now())');
  extra='\nlet idleFixtureClock=null;export function setIdleFixtureClock(value){if(value!==null&&(!Number.isSafeInteger(value)||value<0))throw Error("Invalid fixture clock");idleFixtureClock=value;}\n';
 }
 else if(url===endpoint){
  const marker='serial=0n,lastAck=null';
  if(source.split(marker).length!==2)throw Error('Exact endpoint serial fixture seam is unavailable.');
  source=source.replace(marker,'serial=historyFixtureInitialSerial,lastAck=null');
  extra='\nlet historyFixtureInitialSerial=0n;export function setHistoryFixtureInitialSerial(value){if(typeof value!=="bigint"||value<0n||value>18446744073709551615n)throw Error("Invalid serial fixture.");historyFixtureInitialSerial=value;}\nexport function createHistoryRevisionEndpointForTest(options){const original=options.owner;const owner={check:()=>original.assert(),assert:()=>original.assert(),revalidate:()=>original.revalidate(),acquire:()=>Object.freeze({}),release:()=>{}};const endpoint=createPrivateHistoryRevisionEndpoint({...options,owner});return {...endpoint,request:input=>endpoint.request(input,{})};}\n';
 }
 else if(url===code){
  const marker='const bounded=value=>{';
  if(source.split(marker).length!==2)throw Error('Exact snapshot bounded fault seam is unavailable.');
  source=source.replace(marker,marker+"if(historySnapshotBoundedFault){historySnapshotBoundedFault=false;throw Object.assign(Error('Controlled bounded failure.'),{code:'capacity'});}");
  extra='\nlet historySnapshotBoundedFault=false;export function failNextHistorySnapshotBoundedForTest(){historySnapshotBoundedFault=true;}\nexport {bindGuardedCodePublisher as bindGuardedCodePublisherForTest};\n';
 }
 else extra='\nimport {createPrivateHistoryRevisionEndpoint as fixtureEndpointFactory} from "./history-revision-endpoint.mjs";\nimport {bindGuardedCodePublisherForTest as fixturePublisherBinder} from "./rust-code-adapter.mjs";\nexport const createGuardedHistoryHostForTest=typeof createGuardedHistoryHost === "function" ? input=>createGuardedHistoryHost({...input,endpointFactory:fixtureEndpointFactory,publisherBinder:fixturePublisherBinder}) : undefined;\n';
 return{...result,shortCircuit:true,source:source+extra};
}
