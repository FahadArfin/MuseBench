// Read-only original prepared-file admission. This cannot open a store, start a
// renderer, issue a preparation permit or certify a Work/Finance measurement.
import path from 'node:path';
import {isDeepStrictEqual} from 'node:util';
import {verifyPreparedElectronWorkFinance} from '../src/compat/continuation-preparation-io-v3.mjs';
import {validateMeasurementRunPlan} from '../src/compat/continuation-measurement-contract2.mjs';

const admissions=new WeakMap();
const must=(value,message)=>{if(!value)throw Error('Electron prepared Work/Finance: '+message);};
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
const fields=['fixtureRoot','dataDir','sessionId','sourceSha256','finalSha256'];
function capture(input){
 must(input&&typeof input==='object'&&[Object.prototype,null].includes(Object.getPrototypeOf(input))&&Reflect.ownKeys(input).length===fields.length&&fields.every(k=>{const d=Object.getOwnPropertyDescriptor(input,k);return d&&d.enumerable&&Object.hasOwn(d,'value');}),'exact original preparation binding required');
 for(const key of ['fixtureRoot','dataDir'])must(typeof input[key]==='string'&&path.isAbsolute(input[key])&&path.resolve(input[key])===input[key]&&!input[key].includes('\0'),'canonical disposable paths required');
 must(typeof input.sessionId==='string'&&/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(input.sessionId),'session identity required');
 for(const key of ['sourceSha256','finalSha256'])must(typeof input[key]==='string'&&/^[a-f0-9]{64}$/.test(input[key]),'independent original source/final confirmation pins required');
 return freeze(Object.fromEntries(fields.map(k=>[k,input[k]])));
}

export async function admitElectronWorkFinanceV3Preparation(input){
 const original=capture(input),verified=await verifyPreparedElectronWorkFinance(original);
 const admission=Object.freeze({});admissions.set(admission,{original,verified:freeze(verified)});return admission;
}

// An eventual original renderer owner must revalidate this same private token
// before its exclusive store handoff. That handoff and live ownership are still
// separate work. These closed-profile checks are cooperative consistency, not
// protection against a hostile concurrent writer. Reports are not tokens.
function checkPlan(original,plan){
  validateMeasurementRunPlan(plan);
  must(plan.target==='electron'&&plan.kind==='interactive'&&plan.profileId==='work-finance-active120'&&plan.selection.measurementProfile==='full120s'&&plan.durationMs===120000&&plan.actions.length===42&&plan.activity.buckets.length===12&&plan.phaseSource.owner==='prepared-ui-local'&&plan.phaseSource.coordinator==='none','exact full120 Work/Finance plan required');
  must(plan.sessionId===original.sessionId&&plan.sourceSha256===original.sourceSha256&&plan.preparationSha256===original.finalSha256,'run/preparation binding differs');
}
function describe(original,current,plan){
 return freeze({schemaVersion:1,scope:'electron-work-finance-prepared-files-only',fixtureRoot:original.fixtureRoot,profile:original.dataDir,...structuredClone(current),
  profileId:'work-finance-active120',runPlanBound:plan!==undefined,
  sourceAuthenticated:false,protectedStoreVerified:false,runtimeAuthority:false,presentationProof:false,measurementAcceptance:false,
  remainingBoundary:'actual original renderer Work/Finance pane ownership, input/paint observations, full schedule, and normal close join'});
}

export async function inspectElectronWorkFinanceV3Preparation(admission,{plan}={}){
 const state=admissions.get(admission);must(state,'private prepared-file admission required');
 if(plan!==undefined)checkPlan(state.original,plan);
 const current=await verifyPreparedElectronWorkFinance(state.original);
 must(isDeepStrictEqual(current,state.verified),'original prepared files changed');
 return describe(state.original,current,plan);
}

// This startup caller observes the closed store once before acquiring its
// exclusive lease, then checks the complete inventory again under that lease.
export async function readElectronWorkFinanceBeforeLease(input,plan){
 const original=capture(input);
 checkPlan(original,plan);
 return describe(original,await verifyPreparedElectronWorkFinance(original),plan);
}
