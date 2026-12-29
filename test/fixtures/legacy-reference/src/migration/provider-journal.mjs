import {createWorkProviderService,PROVIDER_ACTIONS} from '../work/providers/index.mjs';
import {createWorkAssetStore} from '../work/assets.mjs';
import {StorageError} from './contracts.mjs';

const fail=code=>{throw new StorageError(code);};
const record=value=>value!==null&&typeof value==='object'&&!Array.isArray(value);
const knownKeys=(value,keys)=>record(value)&&Object.keys(value).every(key=>keys.includes(key));
const text=value=>typeof value==='string'&&value.length>0&&value.length<=256&&!/[\u0000-\u001f]/.test(value);
// The asset store owns these path components; the provider service uses wider
// text IDs, but arbitrary strings cannot safely address managed asset paths.
const assetId=value=>typeof value==='string'&&/^[a-zA-Z0-9_-]{1,128}$/.test(value);
const uuid=value=>typeof value==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value);
const digest=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const same=(left,right)=>JSON.stringify(left)===JSON.stringify(right);
const JOB_KEYS=['id','itemId','revision','providerId','connectionId','action','clientRequestId','request','status','remoteOutcome','assets','transcript','errorCode','progress','createdAt','updatedAt','remoteJobId'];
const REQUEST_KEYS=['itemId','revision','providerId','connectionId','action','clientRequestId','prompt','referenceAssetIds','settings','userAuthorized'];
const OWNER_KEYS=['itemId','revision','providerId','connectionId','action','clientRequestId'];
const SETTING_KEYS=['size','aspect','count','voice','language','speed','duration','mask'];
const OUTPUT_KEYS=['id','hash','name','mediaType','bytes','storageRef','width','height','duration','origin'];
const ORIGIN_KEYS=['type','providerId','model','requestId','prompt','referenceAssetIds','settings','sourceItemId','sourceRevision'];
const MANAGED_KEYS=['id','hash','storageRef','bytes','mediaType','width','height','duration'];

function validateJobIdentity(job,seenJobs,seenRequests){
 if(!knownKeys(job,JOB_KEYS))fail('UNSUPPORTED');
 const request=job.request,requestKey=job.itemId+'\0'+job.clientRequestId;
 if(!uuid(job.id)||seenJobs.has(job.id)||seenRequests.has(requestKey)||!text(job.itemId))fail('CORRUPT');
 if(!Number.isSafeInteger(job.revision)||job.revision<0||![job.providerId,job.connectionId,job.clientRequestId].every(text)||!PROVIDER_ACTIONS.includes(job.action))fail('CORRUPT');
 if(!knownKeys(request,REQUEST_KEYS)||!OWNER_KEYS.every(key=>request[key]===job[key])||request.userAuthorized!==true)fail('CORRUPT');
 if(typeof request.prompt!=='string'||request.prompt.length>20000||!Array.isArray(request.referenceAssetIds)||request.referenceAssetIds.length>16||!request.referenceAssetIds.every(text))fail('CORRUPT');
 // Provider identifiers can be wider than the retained local asset namespace.
 // Preserve these records for reconciliation without interpreting an ID as a path.
 if(!assetId(job.itemId)||!request.referenceAssetIds.every(assetId))fail('UNSUPPORTED');
 const settings=request.settings;
 if(!knownKeys(settings,SETTING_KEYS)||!Number.isInteger(settings.count)||settings.count<1||settings.count>16)fail('CORRUPT');
 if(!Array.isArray(job.assets)||job.assets.length>settings.count)fail('CORRUPT');
 if(![job.createdAt,job.updatedAt].every(value=>typeof value==='string'&&Number.isFinite(Date.parse(value))))fail('CORRUPT');
 if(job.remoteJobId!==undefined&&!text(job.remoteJobId))fail('CORRUPT');
 seenJobs.add(job.id);seenRequests.add(requestKey);
}

function validateTerminalJob(job){
 const knownOutcome=(job.status==='completed'&&job.remoteOutcome==='completed')||
  (job.status==='failed'&&job.remoteOutcome==='rejected')||
  (job.status==='cancelled'&&job.remoteOutcome==='cancelled');
 if(!knownOutcome)fail('UNSUPPORTED');
 if(job.status!=='completed'&&(job.assets.length||job.transcript!==undefined))fail('UNSUPPORTED');
 if(job.status==='completed'&&job.errorCode!==undefined)fail('CORRUPT');
 if(job.errorCode!==undefined&&!text(job.errorCode))fail('CORRUPT');
 if(job.progress!==undefined&&(!Number.isFinite(job.progress)||job.progress<0||job.progress>1))fail('CORRUPT');
}

function validateTranscript(job){
 if(job.assets.length||!Array.isArray(job.transcript)||job.transcript.length>100000)fail('CORRUPT');
 for(const segment of job.transcript){
  if(!knownKeys(segment,['text','start','end'])||typeof segment.text!=='string'||!segment.text.length||segment.text.length>4000||/[\u0000-\u001f]/.test(segment.text))fail('CORRUPT');
  if(!Number.isFinite(segment.start)||segment.start<0||!Number.isFinite(segment.end)||segment.end<=segment.start)fail('CORRUPT');
 }
}

function validateOutput(output,job,seenOutputs){
 if(!knownKeys(output,OUTPUT_KEYS)||seenOutputs.has(output.id)||!assetId(output.id)||!digest(output.hash)||!text(output.name))fail('CORRUPT');
 if(!Number.isSafeInteger(output.bytes)||output.bytes<1||output.bytes>512*1024*1024)fail('CORRUPT');
 const image=job.action.startsWith('image.'),voice=job.action==='audio.voice';
 const mediaTypes=image?['image/png','image/jpeg','image/webp']:voice?['audio/wav','audio/mpeg','audio/ogg','audio/mp4']:['video/mp4','video/webm'];
 if(!mediaTypes.includes(output.mediaType))fail('CORRUPT');
 if(image&&(!Number.isInteger(output.width)||output.width<1||output.width>16384||!Number.isInteger(output.height)||output.height<1||output.height>16384))fail('CORRUPT');
 if((voice||job.action==='video.generate')&&(!Number.isFinite(output.duration)||output.duration<=0||output.duration>3600))fail('CORRUPT');
 if(typeof output.storageRef!=='string'||!/^originals\/[a-f0-9]{64}\.[a-z0-9]{2,5}$/.test(output.storageRef)||!output.storageRef.startsWith('originals/'+output.hash+'.'))fail('CORRUPT');
 const origin=output.origin,request=job.request;
 if(!knownKeys(origin,ORIGIN_KEYS)||origin.type!=='generated'||typeof origin.model!=='string'||origin.model.length>256)fail('CORRUPT');
 if(origin.providerId!==job.providerId||origin.requestId!==(job.remoteJobId??job.id)||origin.sourceItemId!==job.itemId||origin.sourceRevision!==job.revision)fail('CORRUPT');
 if(origin.prompt!==request.prompt||!same(origin.referenceAssetIds,request.referenceAssetIds)||!same(origin.settings,request.settings))fail('CORRUPT');
 seenOutputs.add(output.id);
}

async function verifyManagedOutput(output,job,{files,fileFor,assetRoot}){
 const base=`work/studio/assets/${job.itemId}/assets/`;
 const original=base+output.storageRef;
 fileFor(base+'catalog.json');
 const copied=files.get(original);
 if(!copied||copied.destination!=='data/'+original||copied.sha256!==output.hash||copied.bytes!==output.bytes)fail('CORRUPT');
 fileFor(original);
 const store=createWorkAssetStore({rootDir:assetRoot()});
 const identity={itemId:job.itemId,assetId:output.id,hash:output.hash};
 const owned=await store.describe(identity);
 if(MANAGED_KEYS.some(key=>owned[key]!==output[key]))fail('CORRUPT');
 await store.resolve(identity);
}

// Offline only: this invokes the retained reader with no adapters and no write
// capability. It cannot reconcile, retry, or decide a migration cutover.
export async function validateProviderJournal({entry,files,fileFor,readJson,assetRoot}){
 if(entry.destination!=='data/'+entry.path)fail('CORRUPT');
 const saved=await readJson(fileFor(entry.path),20*1024*1024);
 if(!knownKeys(saved,['version','jobs'])||saved.version!==1||!Array.isArray(saved.jobs)||saved.jobs.length>5000)fail('UNSUPPORTED');
 // The real reader marks unfinished jobs interrupted in memory. Refuse those
 // before reading so that this side effect cannot qualify uncertain work.
 if(saved.jobs.some(job=>!record(job)||!['completed','failed','cancelled'].includes(job.status)))fail('UNSUPPORTED');
 const journal={read:async()=>saved,write:async()=>{throw Error('read-only journal');}};
 const reader=await createWorkProviderService({adapters:[],journal});
 const jobs=await reader.list();
 if(!same(jobs,saved.jobs))fail('CORRUPT');
 const seenJobs=new Set(),seenRequests=new Set();let outputCount=0;
 for(const job of jobs){
  validateJobIdentity(job,seenJobs,seenRequests);
  validateTerminalJob(job);
  if(job.status==='completed'&&job.action==='audio.transcribe')validateTranscript(job);
  else if(job.status==='completed'){
   if(!job.assets.length||job.transcript!==undefined)fail('CORRUPT');
   const seenOutputs=new Set();
   for(const output of job.assets){
    validateOutput(output,job,seenOutputs);
    await verifyManagedOutput(output,job,{files,fileFor,assetRoot});
    outputCount++;
   }
  }
 }
 return {jobs:jobs.length,outputs:outputCount};
}
