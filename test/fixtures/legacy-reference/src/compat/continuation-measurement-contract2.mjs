// Pure supplied-data contracts only. No collector, runtime registration or authority.
import {createHash} from 'node:crypto';
import {MEASUREMENT_CONTRACT,createMeasurementSchedule as legacySchedule,createMeasurementRunPlan as legacyRun} from './continuation-measurement-contract.mjs';
import {CODE_SOURCE_POLICY,CODE_SOURCE_POLICY_SHA256} from './continuation-code-source-policy.mjs';

const must=(ok,message)=>{if(!ok)throw Error('contract2 '+message);};
const hash=value=>createHash('sha256').update(JSON.stringify(value)).digest('hex');
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const copy=structuredClone;
const freeze=v=>{if(v&&typeof v==='object'){for(const child of Object.values(v))freeze(child);Object.freeze(v);}return v;};
const isHash=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const text=v=>typeof v==='string'&&v.length>0&&v.length<=512&&!/[\x00-\x1f\x7f]/.test(v);
const finite=v=>typeof v==='number'&&Number.isFinite(v)&&v>=0;
const integer=v=>Number.isSafeInteger(v)&&v>=0;
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const bindingFields=['sessionId','target','sourceSha256','artifactSha256','corpusSha256','preparationSha256'];
const dimensions=['startup','memory','cpu','applicationInteraction','displayedInteraction','frameMisses','footprint'];
const inputOperations=new Set(['code-draft','library-query','finance-query','editor-title','personal-type']);
const POLICY_SHA256='f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3';
must(CODE_SOURCE_POLICY_SHA256===POLICY_SHA256&&hash(CODE_SOURCE_POLICY)===POLICY_SHA256&&CODE_SOURCE_POLICY.id==='code-source-v3-guard4-cadence250-policy-1'&&CODE_SOURCE_POLICY.measurementContractId==='continuation-measurement-v3-contract-2'&&!Object.hasOwn(CODE_SOURCE_POLICY.requirements,'independentPresentationRequired'),'reviewed source policy binding');
const sourcePolicy=freeze({id:CODE_SOURCE_POLICY.id,sha256:POLICY_SHA256});
const phaseDispatch=freeze({
 startup:{owner:'prepared-ui-local',coordinator:'none',requiredSourceSlots:[],readiness:'prepared-composer-condition'},
 'code-active120':{owner:'guarded-code-source',coordinator:'code-source-3c2',requiredSourceSlots:['ACTIVE','START','END','terminal'],readiness:'prepared-code-and-four-active-source-bodies'},
 'code-idle120':{owner:'prepared-ui-local',coordinator:'none',requiredSourceSlots:[],readiness:'prepared-idle-code'},
 'work-finance-active120':{owner:'prepared-ui-local',coordinator:'none',requiredSourceSlots:[],readiness:'prepared-work-finance-views'},
 'mixed-edit-personal120':{owner:'prepared-ui-local',coordinator:'none',requiredSourceSlots:[],readiness:'prepared-editor-and-three-personal-views'}
});
const phaseTiming=freeze({activeWindow:'fixed-plan-duration',endObservation:'raw-ui-local-monotonic-elapsed-no-normalization',observationAllowance:'phaseObservationAllowanceMs',resourcePhaseWindow:'fixed-active-window-only',authority:'supplied-consistency-only'});
const execution=freeze({enabled:false,missingCapabilities:['actual registered runtime consumers and source-owned collector admission unavailable']});
export const MEASUREMENT_CONTRACT2=freeze({...copy(MEASUREMENT_CONTRACT),id:'continuation-measurement-v3-contract-2',sourcePolicy,phaseDispatch,phaseTiming,preparationRecipeSha256:'59bf35ab0974e1fdeba37670c11813a95b918eac303c303dcf736509f0d57abc',
 dimensionRequirements:{memory:'per-run method/statistic/scope and retained sampling span/count',cpu:'explicit whole-owned-lifetime or independently sampled UI phase',applicationInteraction:'separate event source/input authority/handler-entry origin; ordered unique complete finite input-action coverage; sha256 raw UTF8 action.value without normalization',displayedInteraction:'unavailable-independent-collector',frameMisses:'unavailable-independent-collector'},execution});

// Validate object data before JSON serialization: no accessors, toJSON, cycles,
// sparse arrays, symbols or nonfinite values are interpreted as wire evidence.
function jsonData(value,maxBytes){
 let nodes=0;const seen=new Set();
 function visit(v,depth){
  must(++nodes<=500000&&depth<=24,'data bounds');
  if(v===null||typeof v==='string'||typeof v==='boolean'||typeof v==='number'&&Number.isFinite(v))return;
  must(v&&typeof v==='object'&&!seen.has(v)&&(Array.isArray(v)||[Object.prototype,null].includes(Object.getPrototypeOf(v))),'plain acyclic data');
  seen.add(v);const descriptors=Object.getOwnPropertyDescriptors(v);must(Object.getOwnPropertySymbols(v).length===0,'data symbols');
  if(Array.isArray(v))must(Object.keys(v).length===v.length&&Object.keys(v).every((key,i)=>key===String(i)),'dense array data');
  for(const [key,d]of Object.entries(descriptors)){if(Array.isArray(v)&&key==='length')continue;must(Object.hasOwn(d,'value')&&d.enumerable,'data properties');visit(d.value,depth+1);}
  seen.delete(v);
 }
 visit(value,0);must(Buffer.byteLength(JSON.stringify(value))<=maxBytes,'data byte bound');
}
export function createMeasurementSchedule(options){
 const original=legacySchedule(options);
 return freeze({...original,contractId:MEASUREMENT_CONTRACT2.id,contractSha256:hash(MEASUREMENT_CONTRACT2),sourcePolicy:copy(sourcePolicy),preparationRecipeSha256:MEASUREMENT_CONTRACT2.preparationRecipeSha256,execution:copy(execution)});
}
export function validateMeasurementSchedule(plan){
 jsonData(plan,1024*1024);must(plan?.contractId===MEASUREMENT_CONTRACT2.id&&same(plan,createMeasurementSchedule(plan.selection)),'exact fixed schedule');return plan;
}
export function createMeasurementRunPlan(schedule,pairId,binding){
 validateMeasurementSchedule(schedule);const old=legacyRun(legacySchedule(schedule.selection),pairId,binding);
 const dispatch=phaseDispatch[old.kind==='startup'?'startup':old.profileId];
 must(dispatch,'compiled phase dispatch');
 const phaseSource={...copy(dispatch),sourceDurationMs:dispatch.coordinator==='code-source-3c2'?CODE_SOURCE_POLICY.sourceDurationByUiMs[old.durationMs]:0};
 const plan={...old,phaseSource,contractId:schedule.contractId,contractSha256:schedule.contractSha256,sourcePolicy:copy(sourcePolicy),preparationRecipeSha256:MEASUREMENT_CONTRACT2.preparationRecipeSha256,execution:copy(execution)};
 must(Buffer.byteLength(JSON.stringify(plan))<=MEASUREMENT_CONTRACT2.maxPlanBytes,'run byte bound');return freeze(plan);
}
export function validateMeasurementRunPlan(plan){
 jsonData(plan,MEASUREMENT_CONTRACT2.maxPlanBytes);must(plan?.contractId===MEASUREMENT_CONTRACT2.id,'run contract identity');
 const expected=createMeasurementRunPlan(createMeasurementSchedule(plan.selection),plan.pairId,Object.fromEntries(bindingFields.map(k=>[k,plan[k]])));
 must(same(plan,expected),'exact fixed run');return plan;
}
export function assertMeasurementExecutionReady(){throw Error('contract2 execution unavailable: '+execution.missingCapabilities.join('; '));}

function absent(d){return d.status==='unavailable'||d.status==='failed';}
function suppliedDimension(d,keys){
 if(absent(d)){must(exact(d,['status','reason'])&&text(d.reason),'unavailable dimension fields');return false;}
 must(d.status==='supplied'&&exact(d,['status',...keys]),'supplied dimension fields');return true;
}
const outcome=(eligibility,reason,extra={})=>({eligibility,reason,collectedProof:false,...extra});
function checkObservation(o,p){
 must(exact(o,['schemaVersion','scope','contractId','planSha256','binding','rawSha256','process','environment','workload','cleanup','dimensions'])&&o.schemaVersion===3&&o.scope==='supplied-measurement-contract2-observation'&&o.contractId===p.contractId&&o.planSha256===hash(p)&&isHash(o.rawSha256),'observation identity/binding');
 must(exact(o.binding,bindingFields)&&bindingFields.every(k=>o.binding[k]===p[k]),'run bindings');
 const process=o.process,e=o.environment,w=o.workload,c=o.cleanup;
 must(exact(process,['pid','createdAt','executableSha256','ownerStatus'])&&integer(process.pid)&&process.pid>0&&typeof process.createdAt==='string'&&/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(process.createdAt)&&Number.isFinite(Date.parse(process.createdAt))&&process.executableSha256===p.artifactSha256&&['unchanged','changed','unknown'].includes(process.ownerStatus),'process fields/identity');
 must(exact(e,['build','os','hardwareSha256','runtimeSha256','viewport','dpi','fontsSha256','cacheDefinition','foreground','competingBuilds','uncertainty'])&&['release','debug'].includes(e.build)&&text(e.os)&&isHash(e.hardwareSha256)&&isHash(e.runtimeSha256)&&same(e.viewport,p.viewport)&&finite(e.dpi)&&e.dpi>0&&isHash(e.fontsSha256)&&e.cacheDefinition==='fresh-prepared-profile-warm-uncontrolled-OS-cache'&&typeof e.foreground==='boolean'&&typeof e.competingBuilds==='boolean'&&text(e.uncertainty),'environment fields');
 must(exact(w,['status','consumer','observedCounts','semanticSha256','sourceTraceSha256','activeWindowDurationMs','endObservationElapsedMs','actionIds','activityBuckets','sourcePolicySha256','sourceStatus'])&&['complete','failed','unavailable'].includes(w.status)&&['actual-ui','source-only','synthetic','unavailable'].includes(w.consumer)&&exact(w.observedCounts,Object.keys(p.counts))&&Object.values(w.observedCounts).every(integer)&&isHash(w.semanticSha256)&&isHash(w.sourceTraceSha256)&&finite(w.activeWindowDurationMs)&&finite(w.endObservationElapsedMs)&&Array.isArray(w.actionIds)&&w.actionIds.length<=p.actions.length&&w.actionIds.every(text)&&integer(w.activityBuckets)&&w.activityBuckets<=MEASUREMENT_CONTRACT2.maxEvents&&w.sourcePolicySha256===p.sourcePolicy.sha256&&['complete','failed','unknown'].includes(w.sourceStatus),'workload/source fields');
 must(exact(c,['status','rootExitCode','helperExitCode','accounting','survivors','rawSha256'])&&['normal','forced','unknown'].includes(c.status)&&[c.rootExitCode,c.helperExitCode].every(v=>v===null||Number.isSafeInteger(v))&&['complete','incomplete','unknown'].includes(c.accounting)&&integer(c.survivors)&&isHash(c.rawSha256),'cleanup fields');
 must(exact(o.dimensions,dimensions)&&dimensions.every(name=>o.dimensions[name]&&typeof o.dimensions[name]==='object'),'dimension set');
 return w.status==='complete'&&w.consumer==='actual-ui'&&same(w.observedCounts,p.counts)&&w.sourceStatus==='complete'&&same(w.actionIds,p.actions.map(a=>a.id))&&w.activityBuckets===p.activity.buckets.length&&w.activeWindowDurationMs===p.durationMs&&w.endObservationElapsedMs>=p.durationMs&&w.endObservationElapsedMs<=p.durationMs+p.deadlines.phaseObservationAllowanceMs&&process.ownerStatus==='unchanged'&&e.build==='release'&&e.foreground&&!e.competingBuilds&&c.status==='normal'&&c.rootExitCode===0&&c.helperExitCode===0&&c.accounting==='complete'&&c.survivors===0;
}
function assessDimensions(o,p,base){
 const d=o.dimensions,r={},gate=(ok,reason,extra={})=>outcome(!base?'ineligible':ok?'eligible':'ineligible',!base?'workload/owner/accounting/cleanup prerequisite failed':reason,extra);
 if(suppliedDimension(d.startup,['method','statistic','scope','valueMs','rawSha256'])){
  const a=d.startup;must(a.method==='runner-start-to-usable-composer'&&a.statistic==='single-run'&&a.scope==='owned-launch'&&finite(a.valueMs)&&a.valueMs>0&&isHash(a.rawSha256),'startup method/value');r.startup=gate(a.valueMs<=p.deadlines.readinessMs,'supplied startup boundary',{method:a.method,statistic:a.statistic,scope:a.scope,valueMs:a.valueMs});
 }else r.startup=outcome('inconclusive',d.startup.reason);
 if(suppliedDimension(d.memory,['method','statistic','scope','privateBytes','workingSetBytes','samples'])){
  const a=d.memory,s=a.samples;must(a.method==='sampled-process-tree'&&['median','peak'].includes(a.statistic)&&['ui-phase','whole-owned-lifetime'].includes(a.scope)&&[a.privateBytes,a.workingSetBytes].every(v=>integer(v)&&v>0)&&exact(s,['startMs','endMs','count','rawSha256'])&&finite(s.startMs)&&finite(s.endMs)&&s.endMs>s.startMs&&integer(s.count)&&s.count>0&&isHash(s.rawSha256),'memory method/sampler');
  const steady=p.kind==='interactive'&&a.scope==='ui-phase'&&a.statistic==='median';
  const covered=a.scope!=='ui-phase'||s.startMs===0&&s.endMs===p.durationMs&&s.count>=2;
  r.memory=gate(covered,'supplied sampling scope',{method:a.method,statistic:a.statistic,scope:a.scope,metric:a.statistic==='peak'?'peak-sampled-private-bytes':steady?'steady-ui-phase-median-private-bytes':'whole-owned-lifetime-median-private-bytes',privateBytes:a.privateBytes,workingSetBytes:a.workingSetBytes,sampleRange:{...s,durationMs:s.endMs-s.startMs},steadyStateGate:base&&covered&&steady?'eligible':'inconclusive'});
 }else r.memory=outcome('inconclusive',d.memory.reason,{steadyStateGate:'inconclusive'});
 if(suppliedDimension(d.cpu,['method','statistic','scope','userMs','kernelMs','durationMs','rawSha256'])){
  const a=d.cpu;must(a.statistic==='total'&&[a.userMs,a.kernelMs,a.durationMs,a.userMs+a.kernelMs].every(finite)&&isHash(a.rawSha256)&&(a.scope==='whole-owned-lifetime'&&a.method==='owned-job-terminal-counters'||a.scope==='ui-phase'&&a.method==='owned-process-phase-deltas'),'CPU method/scope');
  r.cpu=gate(a.scope==='whole-owned-lifetime'?a.durationMs>=o.workload.endObservationElapsedMs:a.durationMs===p.durationMs,'supplied CPU scope',{method:a.method,statistic:a.statistic,scope:a.scope,metric:a.scope==='whole-owned-lifetime'?'whole-owned-lifetime-cpu-ms':'ui-phase-cpu-ms',value:a.userMs+a.kernelMs,durationMs:a.durationMs});
 }else r.cpu=outcome('inconclusive',d.cpu.reason);
 if(suppliedDimension(d.footprint,['method','statistic','scope','installedBytes','downloadBytes','rawSha256'])){
  const a=d.footprint;must(a.method==='sealed-artifact-bytes'&&a.statistic==='single-artifact'&&a.scope==='installed-and-download'&&[a.installedBytes,a.downloadBytes].every(v=>integer(v)&&v>0)&&isHash(a.rawSha256),'footprint method/value');r.footprint=gate(true,'supplied artifact sizes',{method:a.method,statistic:a.statistic,scope:a.scope,installedBytes:a.installedBytes,downloadBytes:a.downloadBytes});
 }else r.footprint=outcome('inconclusive',d.footprint.reason);
 if(suppliedDimension(d.applicationInteraction,['method','statistic','scope','clock','eventSource','inputAuthority','timingOrigin','samples'])){
  const a=d.applicationInteraction;must(a.method==='input-handler-entry-to-matching-application-update'&&a.statistic==='raw-samples'&&a.scope==='ui-phase'&&a.clock==='same-process-monotonic-ms'&&a.timingOrigin==='handler-entry'&&['application-event','synthetic-callback','programmatic','unknown'].includes(a.eventSource)&&['application-only','sky-dispatch-observed','synthetic-only','unknown'].includes(a.inputAuthority)&&Array.isArray(a.samples)&&a.samples.length>0&&a.samples.length<=p.eventBudget,'application method/authority');
  must(a.eventSource==='synthetic-callback'?a.inputAuthority==='synthetic-only':a.inputAuthority!=='synthetic-only','event source/authority correspondence');
  const intended=p.actions.filter(action=>inputOperations.has(action.operation)),seenObservations=new Set(),seenActions=new Set(),values=[],timedActionIds=[];let invalid=false,lastIndex=-1;
  for(const s of a.samples){
   must(exact(s,['observationId','actionId','viewId','epoch','handlerMs','updateMs','contentSha256','rawSha256'])&&text(s.observationId)&&text(s.actionId)&&text(s.viewId)&&integer(s.epoch)&&s.epoch>0&&finite(s.handlerMs)&&finite(s.updateMs)&&isHash(s.contentSha256)&&isHash(s.rawSha256),'application sample fields');
   const index=intended.findIndex(action=>action.id===s.actionId),action=intended[index];
   const matches=action&&typeof action.value==='string'&&s.contentSha256===createHash('sha256').update(action.value,'utf8').digest('hex')&&s.handlerMs>=action.atMs&&s.updateMs>=s.handlerMs&&s.updateMs<=action.deadlineMs;
   if(!matches||seenObservations.has(s.observationId)||seenActions.has(s.actionId)||index<=lastIndex)invalid=true;
   seenObservations.add(s.observationId);seenActions.add(s.actionId);timedActionIds.push(s.actionId);lastIndex=index;values.push(s.updateMs-s.handlerMs);
  }
  const complete=same(timedActionIds,intended.map(action=>action.id));
  const evidence={method:a.method,statistic:a.statistic,scope:a.scope,clock:a.clock,eventSource:a.eventSource,inputAuthority:a.inputAuthority,timingOrigin:a.timingOrigin,timedActionIds,requiredActionIds:intended.map(action=>action.id),coverage:invalid?'invalid':complete?'complete':'partial',contentHashMethod:'sha256-raw-utf8-no-normalization',physicalInputVerified:false};
  if(invalid)r.applicationInteraction=gate(false,'mismatching/repeated/out-of-order timed action',evidence);
  else{values.sort((a,b)=>a-b);r.applicationInteraction=gate(true,'supplied matching handler/update',{...evidence,p50Ms:values[Math.ceil(values.length*.5)-1],p95Ms:values[Math.ceil(values.length*.95)-1]});if(base&&(!complete||a.eventSource!=='application-event'||a.inputAuthority==='unknown'))r.applicationInteraction.eligibility='descriptive-only';}
 }else r.applicationInteraction=outcome(p.actions.some(action=>inputOperations.has(action.operation))?'inconclusive':'not-applicable',d.applicationInteraction.reason,{physicalInputVerified:false});
 for(const name of ['displayedInteraction','frameMisses']){must(absent(d[name])&&suppliedDimension(d[name],[] )===false,'independent collector unavailable; supplied display claims forbidden');r[name]=outcome('inconclusive',d[name].reason);}
 return r;
}
export function assessSuppliedRun(observation,plan){
 validateMeasurementRunPlan(plan);jsonData(observation,256*1024);const base=checkObservation(observation,plan),result=assessDimensions(observation,plan,base);
 return freeze({contractConsistency:'consistent-supplied-observations',collectedProof:false,runtimeAdmission:false,productDecision:'unverified',workload:outcome(base?'eligible':'ineligible',base?'supplied prerequisites consistent':'supplied prerequisite failure'),normalCleanup:outcome(observation.cleanup.status==='normal'&&observation.cleanup.accounting==='complete'&&observation.cleanup.rootExitCode===0&&observation.cleanup.helperExitCode===0&&observation.cleanup.survivors===0?'eligible':'ineligible','supplied cleanup only'),dimensions:result});
}

function comparisonEnvironment(o){const e=o.environment;return[e.os,e.hardwareSha256,e.viewport,e.dpi,e.fontsSha256,e.cacheDefinition];}
export function assessSuppliedComparison(report,schedule){
 validateMeasurementSchedule(schedule);jsonData(report,8*1024*1024);must(exact(report,['schemaVersion','scope','contractId','scheduleSha256','samples'])&&report.schemaVersion===3&&report.scope==='supplied-measurement-contract2-report'&&report.contractId===schedule.contractId&&report.scheduleSha256===hash(schedule)&&Array.isArray(report.samples)&&report.samples.length<=schedule.pairs.length*2,'report identity/rows');
 const rows=new Map();for(const row of report.samples){must(exact(row,['plan','observation']),'report row fields');const p=row.plan;validateMeasurementRunPlan(p);must(same(p.selection,schedule.selection)&&schedule.pairs.some(pair=>pair.id===p.pairId&&pair.order.includes(p.target)),'row schedule binding');const key=p.pairId+':'+p.target;must(!rows.has(key),'duplicate report row');rows.set(key,{...row,result:assessSuppliedRun(row.observation,p)});}
 const grouping=[...schedule.conditions.map(c=>({kind:'startup',conditionId:c.id,mode:c.mode,requiredPairs:20})),...schedule.workloads.map(id=>({kind:'interactive',profileId:id,requiredPairs:5}))];
 const groups=grouping.map(group=>{
  const pairs=schedule.pairs.filter(p=>p.kind===group.kind&&(group.kind==='startup'?p.conditionId===group.conditionId:p.profileId===group.profileId));
  const suppliedPairs=pairs.map(pair=>pair.order.map(target=>rows.get(pair.id+':'+target))),complete=schedule.selection.measurementProfile==='full120s'&&pairs.length===group.requiredPairs&&suppliedPairs.every(pair=>pair.every(Boolean));
  const environments=new Set(),targetInputs=new Map();
  for(const row of suppliedPairs.flat().filter(Boolean)){
   environments.add(JSON.stringify(comparisonEnvironment(row.observation)));
   const signature=JSON.stringify([row.plan.artifactSha256,row.plan.sourceSha256,row.plan.corpusSha256,row.observation.environment.runtimeSha256]);
   const signatures=targetInputs.get(row.plan.target)??new Set();signatures.add(signature);targetInputs.set(row.plan.target,signatures);
  }
  const stable=environments.size<=1&&[...targetInputs.values()].every(signatures=>signatures.size===1);
  const output={...group,suppliedPairs:suppliedPairs.filter(pair=>pair.every(Boolean)).length,dimensions:{}};
  for(const name of dimensions){
   let eligible=complete&&stable,inconclusive=false;const methods=new Set(),actionCoverage=new Set();let steady=true;
   for(const pair of suppliedPairs){if(!pair.every(Boolean)){eligible=false;continue;}const [a,b]=pair;
    const equivalent=a.observation.workload.semanticSha256===b.observation.workload.semanticSha256&&a.plan.sourceSha256===b.plan.sourceSha256&&a.plan.corpusSha256===b.plan.corpusSha256&&same(comparisonEnvironment(a.observation),comparisonEnvironment(b.observation));
    if(!equivalent)eligible=false;
    for(const row of pair){const d=row.result.dimensions[name];if(d.eligibility!=='eligible'){eligible=false;if(['inconclusive','descriptive-only'].includes(d.eligibility))inconclusive=true;}if(name==='memory'&&d.steadyStateGate!=='eligible')steady=false;methods.add(JSON.stringify([d.method,d.statistic,d.scope,d.metric,d.eventSource,d.inputAuthority,d.timingOrigin]));if(name==='applicationInteraction')actionCoverage.add(JSON.stringify(d.timedActionIds));}
   }
   if(methods.size!==1)eligible=false;
   const differentCoverage=name==='applicationInteraction'&&actionCoverage.size>1;
   output.dimensions[name]=outcome(eligible?'eligible':differentCoverage||methods.size!==1?'ineligible':complete&&inconclusive?'inconclusive':'ineligible',eligible?'complete equivalent supplied pairs':'missing/ineligible/inequivalent supplied pairs',{...(name==='memory'?{steadyStateGate:eligible&&steady?'eligible':'inconclusive'}:{})});
  }
  return output;
 });
 return freeze({scope:'supplied-contract2-comparison-only',contractConsistency:'consistent-supplied-observations',collectedProof:false,runtimeAdmission:false,productDecision:'unverified',matrixCompleteness:schedule.selection.measurementProfile==='diagnostic30s'?'diagnostic-incomplete':schedule.selection.scope==='matrix'&&rows.size===schedule.pairs.length*2?'complete-supplied-rows':'incomplete',groups});
}
