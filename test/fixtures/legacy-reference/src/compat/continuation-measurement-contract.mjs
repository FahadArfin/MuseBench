// Versioned, finite measurement definitions only. No runtime adapter or authority.
import {createHash} from 'node:crypto';

const fail=(ok,message)=>{if(!ok)throw Error('v3 '+message);};
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const digest=value=>createHash('sha256').update(typeof value==='string'?value:JSON.stringify(value)).digest('hex');
const isHash=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
const copy=value=>structuredClone(value);
const finitePositive=value=>Number.isFinite(value)&&value>0;
const profiles=[
 {id:'code-active120',mode:'native-only',conditionId:'prepared-native-code',counts:{history:10000,historyWindow:600,streams:4},activity:'continuous-four-streams-and-actions'},
 {id:'work-finance-active120',mode:'native-only',conditionId:'prepared-native-code',counts:{work:1000,finance:25000},activity:'alternating-library-and-finance'},
 {id:'mixed-edit-personal120',mode:'mixed-webview',conditionId:'prepared-mixed-code',counts:{work:1,personalViews:3},activity:'editor-and-local-personal'},
 {id:'code-idle120',mode:'native-only',conditionId:'prepared-native-code',counts:{history:10000,historyWindow:600,streams:0},activity:'idle'},
];
const conditions=[
 {id:'prepared-native-code',mode:'native-only',counts:{history:10000,historyWindow:600,streams:0},cache:'fresh-prepared-profile-warm-uncontrolled-OS-cache'},
 {id:'prepared-mixed-code',mode:'mixed-webview',counts:{history:10000,historyWindow:600,streams:0,work:1,personalViews:3},cache:'fresh-prepared-profile-warm-uncontrolled-OS-cache'},
];
const unavailable=['v3 runtime consumers and activity observers unavailable','independent presentation collector and action-to-displayed-frame authority unavailable'];
export const MEASUREMENT_CONTRACT=freeze({
 id:'continuation-measurement-v3-contract-1',profiles,conditions,actionSets:Object.fromEntries(profiles.map(p=>[p.id,{full120s:actionsFor(p.id,120000),diagnostic30s:actionsFor(p.id,30000)}])),startupRepetitions:20,interactiveRepetitions:5,
 durationMs:120000,diagnosticDurationMs:30000,viewport:{width:1200,height:850},maxPlanBytes:16384,maxEvents:512,
 eventAllowance:{fixed:32,perAction:5,perActivityBucket:2,focusRetries:40},
 deadlines:{readinessMs:60000,phaseObservationAllowanceMs:5000,normalCloseByMs:195000,supervisorByMs:210000},
 requiredAccounting:'owned-job-lifetimes-plus-live-snapshots',
 additionalUnresolved:['golden-large-library-10000','encoding-active120','all-existing-product-parity-gates'],
 execution:{enabled:false,missingCapabilities:unavailable},
});

function profileFor(id){const p=profiles.find(p=>p.id===id);fail(p,'unsupported fixed profile');return p;}
function actionsFor(profileId,durationMs){
 const actions=[];
 const add=(cycle,base,steps,end)=>{for(const [operation,offset,value]of steps){const atMs=base+offset;if(atMs>=durationMs)continue;actions.push({id:`${profileId}-${actions.length+1}`,operation,atMs,deadlineMs:Math.min(end,durationMs),cycle,...(value===undefined?{}:{value})});}};
 if(profileId==='code-active120')for(let cycle=0;cycle<6;cycle++)add(cycle,cycle*20000,[['code-select',0,cycle%5],['code-history-prepend',4000,cycle],['code-draft',8000,`Measurement Code ${cycle} café 漢字`],['code-save',12000]],cycle*20000+18000);
 if(profileId==='work-finance-active120')for(let cycle=0;cycle<12;cycle++)add(cycle,cycle*10000,cycle%2===0?
  [['library-query',0,`Synthetic library ${String(Math.floor((cycle===10?999:cycle*80)/100)).padStart(2,'0')}`],['library-scroll',3000,cycle===10?999:cycle*80],['library-select-only',6000,cycle===10?999:cycle*80]]:
  [['finance-query',0,`Synthetic transaction ${cycle}`],['finance-scroll',3000,cycle*1000],['finance-budget',6000,cycle%4===1?250000:260000],['finance-summary',8000]],(cycle+1)*10000);
 if(profileId==='mixed-edit-personal120')for(let cycle=0;cycle<6;cycle++)add(cycle,cycle*20000,[['editor-open',0],['editor-title',2000,`Measurement design ${cycle}`],['editor-undo',4000],['editor-redo',6000],['editor-save',8000],['personal-chat',10000],['personal-type',12000,`Measurement local ${cycle} 🌐`],['personal-collections',14000],['personal-meta',16000],['personal-chat-return',17000]],(cycle+1)*20000);
 return actions;
}

function selection(options){
 fail(options&&typeof options==='object'&&!Array.isArray(options),'options required');
 fail(Object.keys(options).every(key=>['version','seed','measurementProfile','scope','profileId'].includes(key)),'unknown option');
 fail(options.version===undefined||options.version===3,'version required');
 const {seed=20261106,measurementProfile,scope,profileId}=options;
 fail(Number.isSafeInteger(seed),'integer seed required');
 fail(['diagnostic30s','full120s'].includes(measurementProfile),'explicit measurementProfile required');
 fail(['profile','matrix'].includes(scope),'explicit scope required');
 if(scope==='matrix')fail(measurementProfile==='full120s'&&profileId===undefined,'matrix cannot be filtered or diagnostic');
 else profileFor(profileId);
 return {seed,measurementProfile,scope,...(scope==='profile'?{profileId}:{})};
}

export function createMeasurementSchedule(options){
 const selected=selection(options),{seed,measurementProfile,scope,profileId}=selected;
 const chosen=scope==='matrix'?profiles:[profileFor(profileId)];
 const startupConditions=scope==='matrix'?conditions:conditions.filter(c=>c.id===chosen[0].conditionId);
 const pairs=[];let orderIndex=0;
 const add=row=>pairs.push({...row,order:orderIndex++%2?['native','electron']:['electron','native']});
 for(const c of startupConditions)for(let i=0;i<(scope==='matrix'?20:1);i++)add({id:`${c.id}-startup-${i}`,kind:'startup',profileId:'startup',conditionId:c.id,mode:c.mode,counts:copy(c.counts),durationMs:0});
 for(const p of chosen)for(let i=0;i<(measurementProfile==='full120s'?5:1);i++)add({id:`${p.id}-${i}`,kind:'interactive',profileId:p.id,conditionId:p.conditionId,mode:p.mode,counts:copy(p.counts),durationMs:measurementProfile==='full120s'?120000:30000});
 let state=seed>>>0;const random=()=>{state^=state<<13;state^=state>>>17;state^=state<<5;return(state>>>0)/2**32;};
 for(let i=pairs.length-1;i>0;i--){const j=Math.floor(random()*(i+1));[pairs[i],pairs[j]]=[pairs[j],pairs[i]];}
 return {schemaVersion:3,scope:'current-continuation',contractId:MEASUREMENT_CONTRACT.id,contractSha256:digest(MEASUREMENT_CONTRACT),selection:selected,conditions:copy(startupConditions),workloads:chosen.map(p=>p.id),pairs,requiredAccounting:MEASUREMENT_CONTRACT.requiredAccounting,execution:copy(MEASUREMENT_CONTRACT.execution)};
}

export function validateMeasurementSchedule(plan){
 fail(plan?.schemaVersion===3&&plan.scope==='current-continuation','schedule identity required');
 const expected=createMeasurementSchedule(plan.selection);
 fail(same(plan,expected),'schedule differs from fixed contract (modes, counts, conditions, ordering or repetitions)');
 return plan;
}

const bindingFields=['sessionId','target','sourceSha256','artifactSha256','corpusSha256','preparationSha256'];
function validateBindings(binding){
 fail(binding&&Object.keys(binding).length===bindingFields.length&&Object.keys(binding).every(k=>bindingFields.includes(k)),'exact run bindings required');
 fail(/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(binding.sessionId),'session identity required');
 fail(['native','electron'].includes(binding.target),'target required');
 for(const field of bindingFields.slice(2))fail(isHash(binding[field]),field+' required');
}

export function createMeasurementRunPlan(schedule,pairId,binding){
 validateMeasurementSchedule(schedule);validateBindings(binding);
 const pair=schedule.pairs.find(p=>p.id===pairId);fail(pair,'unknown pair');
 const definition=pair.kind==='interactive'?profileFor(pair.profileId):null;
 const actions=definition?copy(MEASUREMENT_CONTRACT.actionSets[definition.id][schedule.selection.measurementProfile]):[];
 const buckets=definition&&definition.activity!=='idle'?Array.from({length:pair.durationMs/10000},(_,i)=>({startMs:i*10000,endMs:(i+1)*10000})):[];
 const allowance=MEASUREMENT_CONTRACT.eventAllowance,eventBudget=allowance.fixed+actions.length*allowance.perAction+buckets.length*allowance.perActivityBucket+allowance.focusRetries;
 const plan={schemaVersion:3,scope:'current-continuation',contractId:schedule.contractId,contractSha256:schedule.contractSha256,selection:copy(schedule.selection),pairId,...binding,kind:pair.kind,profileId:pair.profileId,conditionId:pair.conditionId,mode:pair.mode,counts:copy(pair.counts),durationMs:pair.durationMs,providers:false,viewport:copy(MEASUREMENT_CONTRACT.viewport),actions,activity:{kind:definition?.activity??'startup',buckets},eventBudget,deadlines:copy(MEASUREMENT_CONTRACT.deadlines),execution:copy(MEASUREMENT_CONTRACT.execution)};
 fail(eventBudget<=MEASUREMENT_CONTRACT.maxEvents,'event budget exceeded');
 fail(Buffer.byteLength(JSON.stringify(plan))<=MEASUREMENT_CONTRACT.maxPlanBytes,'plan byte budget exceeded');
 return plan;
}

export function validateMeasurementRunPlan(plan){
 fail(plan&&Buffer.byteLength(JSON.stringify(plan))<=16384,'plan byte budget exceeded');
 const binding=Object.fromEntries(bindingFields.map(k=>[k,plan[k]]));
 const expected=createMeasurementRunPlan(createMeasurementSchedule(plan.selection),plan.pairId,binding);
 fail(same(plan,expected),'run differs from fixed contract');return plan;
}

// Deliberately unconditional for this contract-only slice. Self-attested JSON,
// signatures, capability flags and valid templates cannot enable any execution.
export function assertMeasurementExecutionReady(){throw Error('v3 execution unavailable: '+unavailable.join('; '));}

export function evaluateMeasurementCosts(report,plan){
 const missing=[];
 try{validateMeasurementSchedule(plan);}catch(error){return{accepted:false,missing:['supported full continuation measurement contract: '+error.message],decision:'unverified'};}
 missing.push(...unavailable);
 if(plan.selection.scope==='profile')missing.push('profile-only measurement; complete matrix remains unverified');
 if(plan.selection.measurementProfile==='diagnostic30s')missing.push('diagnostic-incomplete-matrix');
 if(report?.schemaVersion!==3||report.scope!=='current-continuation')missing.push('current continuation scope');
 if(report?.planSha256!==digest(plan))missing.push('exact randomized plan');
 if(report?.processAccounting!==plan.requiredAccounting)missing.push('complete owned lifetime accounting');
 const samples=Array.isArray(report?.samples)?report.samples:[];
 if(samples.length!==plan.pairs.length*2)missing.push('complete paired matrix');
 const expectedKeys=new Set(plan.pairs.flatMap(p=>p.order.map(t=>p.id+':'+t)));
 if(samples.some(s=>!expectedKeys.has(s?.pairId+':'+s?.target)))missing.push('unexpected sample');
 for(const pair of plan.pairs){
  for(const target of pair.order){
   const key=pair.id+':'+target,rows=samples.filter(s=>s?.pairId===pair.id&&s?.target===target);
   if(rows.length!==1){missing.push(key+' missing/duplicate');continue;}
   const s=rows[0];
   if(s.profileId!==pair.profileId||s.conditionId!==pair.conditionId||s.mode!==pair.mode||!same(s.counts,pair.counts))missing.push(key+' profile/condition/count binding');
   if(s.status!=='recorded'||!['rawSha256','artifactSha256','semanticSha256','sourceSha256'].every(k=>isHash(s[k]))||s.cleanupConfirmed!==true)missing.push(key+' provenance/cleanup');
   if(!['startupMs','footprintBytes','privateBytes','workingSetBytes'].every(k=>finitePositive(s[k]))||!Number.isFinite(s.cpuMs)||s.cpuMs<0||s.lifetimeAccountingComplete!==true)missing.push(key+' cost metrics');
   if(!Number.isFinite(s.actualDurationMs)||s.actualDurationMs<pair.durationMs||pair.kind==='interactive'&&pair.profileId!=='code-idle120'&&(!Array.isArray(s.inputPresentMs)||!s.inputPresentMs.length||s.inputPresentMs.some(n=>!Number.isFinite(n)||n<0)))missing.push(key+' duration/input presentation');
  }
  const a=samples.find(s=>s?.pairId===pair.id&&s.target==='native'),b=samples.find(s=>s?.pairId===pair.id&&s.target==='electron');
  if(a&&b&&(a.semanticSha256!==b.semanticSha256||a.sourceSha256!==b.sourceSha256||!same(a.encoderSettings,b.encoderSettings)))missing.push(pair.id+' inequivalent workloads');
 }
 return {accepted:false,missing,decision:'unverified'};
}

export function describeMeasurementCosts(report,plan){
 const acceptance=evaluateMeasurementCosts(report,plan),rows=[];
 try{validateMeasurementSchedule(plan);}catch{return{scope:'unverified v3 contract',rows,acceptance};}
 const median=values=>{const xs=values.filter(Number.isFinite).sort((a,b)=>a-b);return xs.length?(xs.length%2?xs[(xs.length-1)/2]:(xs[xs.length/2-1]+xs[xs.length/2])/2):null;};
 const groups=[...plan.conditions.map(c=>({kind:'startup',conditionId:c.id,mode:c.mode})),...plan.workloads.map(id=>({kind:'interactive',profileId:id,mode:profileFor(id).mode}))];
 for(const group of groups)for(const metric of ['startupMs','privateBytes','workingSetBytes','cpuMs','footprintBytes']){
  const pairs=[];
  for(const p of plan.pairs.filter(p=>p.kind===group.kind&&(group.kind==='startup'?p.conditionId===group.conditionId:p.profileId===group.profileId))){
   const a=report?.samples?.filter(s=>s.pairId===p.id&&s.target==='native')??[],b=report?.samples?.filter(s=>s.pairId===p.id&&s.target==='electron')??[];
   if(a.length===1&&b.length===1&&[a[0],b[0]].every(s=>s.status==='recorded'&&s.mode===p.mode&&s.conditionId===p.conditionId&&s.profileId===p.profileId&&same(s.counts,p.counts)&&Number.isFinite(s[metric]))&&a[0].semanticSha256===b[0].semanticSha256&&a[0].sourceSha256===b[0].sourceSha256&&same(a[0].encoderSettings,b[0].encoderSettings))pairs.push({native:a[0][metric],electron:b[0][metric]});
  }
  rows.push({...group,metric,pairedSamples:pairs.length,nativeMedian:median(pairs.map(p=>p.native)),electronMedian:median(pairs.map(p=>p.electron)),medianNativeToElectronRatio:median(pairs.filter(p=>p.electron>0).map(p=>p.native/p.electron))});
 }
 return{scope:'descriptive equivalent recorded pairs by condition/profile only; no acceptance or improvement inferred',rows,acceptance};
}
