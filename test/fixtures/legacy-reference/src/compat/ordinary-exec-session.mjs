import path from 'node:path';
import {lstat} from 'node:fs/promises';

const unavailable=()=>Object.assign(Error('The native Muse CLI permission check is unavailable.'),{code:'unavailable'});
const uncertainRelease=()=>Object.assign(Error('Restricted exec cleanup could not be confirmed.'),{code:'exec-cleanup-unknown'});
const keys=(value,names)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).sort().join(',')===[...names].sort().join(',');
const readinessFlags=['runner_trusted','runner_version_matches','sandbox_users_ready','capabilities_ready','restricted_network_required','wfp_ready'];

export async function assertDefaultCliWorkspace(binding,root){
 await binding.assertCurrent();
 if(await binding.authorizeProject(root)!==root)throw unavailable();
 // Only an absent encrypted billing file establishes the original default CLI mode.
 const billing=await lstat(path.join(binding.dataDir,'code-billing.bin')).catch(error=>{
  if(error.code==='ENOENT')return null;
  throw unavailable();
 });
 if(billing)throw unavailable();
 await binding.assertCurrent();
}

export function sameExecOwner(connection,scope){
 return !!connection&&connection.projectId===scope.projectId&&connection.taskId===scope.taskId
  &&connection.root===scope.root&&connection.sessionId===scope.sessionId;
}

export async function readOrdinaryExec(binding,method,scope,read){
 const connect=method==='code.runtime.connect';
 if(connect)await assertDefaultCliWorkspace(binding,scope.root);
 // Disconnect can release the exact grant after a billing setting has changed.
 let result;
 try{result=await read(scope);}catch(error){
  if(!connect&&error.code!=='stale')throw uncertainRelease();
  throw error;
 }
 const fields=['projectId','taskId','root','selection','sessionId','cleanup'];
 if(connect)fields.push('hostVersion','shellEnabled','sandboxReadiness','configurationVerified','managedConfigurationAbsent','formatVerified');
 if(!keys(result,fields)||!sameExecOwner(result,scope)||result.selection!==scope.selection||result.cleanup!=='confirmed')throw connect?unavailable():uncertainRelease();
 if(connect){
  await assertDefaultCliWorkspace(binding,scope.root);
  const readiness=result.sandboxReadiness;
  if(result.hostVersion!=='1.4.14'||typeof result.shellEnabled!=='boolean'||!keys(readiness,['backend','status',...readinessFlags])||
     readiness.backend!=='windows_elevated'||readiness.status!=='ready'||readinessFlags.some(name=>readiness[name]!=='true')||
     result.configurationVerified!==true||result.managedConfigurationAbsent!==true||result.formatVerified!==true)throw unavailable();
 }
 return result;
}

export function connectedExecState(state,evidence){
 return {...state,status:'idle',reason:null,transport:'exec',sessionId:evidence.sessionId,nativeSessionId:null,hostVersion:evidence.hostVersion,sdkVersion:evidence.hostVersion,
  fullAccess:false,effectiveFullAccess:false,shellEnabled:evidence.shellEnabled,effectiveShellEnabled:evidence.shellEnabled,
  shellUnavailableReason:evidence.shellEnabled?null:'File editing is available. The workspace is inside the CLI profile.',
  permissionVerified:true,permissionProfile:':ask-me',sandboxReadiness:{...evidence.sandboxReadiness},liveVerified:false,
  planning:false,planReadOnlyEnforced:false,publicWebEnabled:false,webSearchEnabled:true,webFetchEnabled:false,
  inputAccepted:false,pending:null,cleanup:'confirmed',billingSource:'cli'};
}

export function disconnectedExecState(state){
 return {...state,status:'unavailable',reason:'Disconnected. Connect again to verify the native runtime.',sessionId:null,nativeSessionId:null,
  fullAccess:false,effectiveFullAccess:false,shellEnabled:false,effectiveShellEnabled:false,shellUnavailableReason:null,
  permissionVerified:false,permissionProfile:null,sandboxReadiness:null,liveVerified:false,planning:false,planReadOnlyEnforced:false,
  publicWebEnabled:false,webSearchEnabled:false,webFetchEnabled:false,pending:null,cleanup:'confirmed',modelCatalog:undefined};
}
