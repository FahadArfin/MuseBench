// Closed, opt-in native Code fixture. All output is synthetic and remains inside
// the source controller's normal runtime/event/receipt path.
import path from 'node:path';
import {createCodeRuntime} from '../runtime/selector.mjs';

export const CLOSED_RUNTIME_FIXTURE='closed-v1';
const CURRENT_REQUEST_BOUNDARY='\n\nCurrent request:\n';
const SCENARIOS=new Set(['complete','approval','question','steer','unknown','child']);

function currentFixtureScenario(prompt){
 // composeChatContext appends this exact final section after all JSON-encoded
 // history. An extra boundary or any text besides one literal token fails closed.
 const start=typeof prompt==='string'?prompt.indexOf(CURRENT_REQUEST_BOUNDARY):-1;
 if(start<0||prompt.indexOf(CURRENT_REQUEST_BOUNDARY,start+CURRENT_REQUEST_BOUNDARY.length)!==-1)throw Object.assign(Error('Closed fixture requires one literal current request.'),{inputAdmission:'not-sent'});
 const request=prompt.slice(start+CURRENT_REQUEST_BOUNDARY.length),match=/^\[\[fixture:(complete|approval|question|steer|unknown|child)\]\]$/.exec(request);
 if(!match||!SCENARIOS.has(match[1]))throw Object.assign(Error('Closed fixture requires one literal current request.'),{inputAdmission:'not-sent'});
 return match[1];
}

export function createClosedRuntimeFixture({fixtureRoot}){
 let instance=0;
 const makeRuntime=()=>{
  const number=++instance,listeners=new Set(),timers=new Set();
  let state={status:'unavailable',transport:'exec',permissionVerified:false,cleanup:'confirmed',messages:[],pending:null,runId:null,simulation:true,liveVerified:false},turn=0,closed=false,dispatched=false;
  const snapshot=()=>structuredClone(state);
  const emit=patch=>{state={...state,...patch};for(const listener of listeners)listener(snapshot());};
  const later=(ms,callback)=>{const timer=setTimeout(()=>{timers.delete(timer);if(!closed)callback();},ms);timers.add(timer);};
  const finish=text=>{emit({messages:[{id:`fixture-message-${number}-${turn}`,kind:'agentMessage',text}],status:'completed',cleanup:'confirmed',pending:null,operationBusy:false,foregroundActive:false});dispatched=false;};
  return{
   snapshot,statusSnapshot:()=>({status:state.status,cleanup:state.cleanup,pending:!!state.pending,childrenBusy:!!state.childrenBusy}),
   subscribe(listener){listeners.add(listener);return()=>listeners.delete(listener);},
   async connect(input){
    const relative=path.relative(fixtureRoot,input.workspaceRoot??'');
    if(!relative||relative==='..'||relative.startsWith('..'+path.sep)||path.isAbsolute(relative)||input.binary||input.workspaceTools||input.toolDiscovery)throw Error('Closed fixture accepts only an owned project without external capabilities.');
    if(!['exec','msp'].includes(input.transport)||input.transport==='msp'&&input.fullAccess!==true)throw Error('Closed fixture transport requires an explicit supported mode.');
    closed=false;dispatched=false;
    const sessionId=`fixture-session-${number}`;
    emit({status:'idle',transport:input.transport,fullAccess:input.fullAccess===true,effectiveFullAccess:false,effectiveShellEnabled:false,shellEnabled:false,permissionVerified:true,cleanup:'confirmed',sessionId,nativeSessionId:sessionId,sessionSeeded:true,durableSessions:input.transport==='msp',steeringSupported:true,questionsSupported:true,childControlsSupported:false,modelsSupported:false,interactiveAvailable:true,pending:null,runId:null,messages:[],simulation:true,liveVerified:false});
   },
   async disconnect(){for(const timer of timers)clearTimeout(timer);timers.clear();closed=true;emit({status:'closed',permissionVerified:false,cleanup:'confirmed',pending:null,operationBusy:false,foregroundActive:false,childrenBusy:false});},
   async send(input){
    if(!state.permissionVerified||dispatched)throw Object.assign(Error('Closed fixture request was already dispatched.'),{inputAdmission:'not-sent'});
    const scenario=currentFixtureScenario(input.text);
    dispatched=true;turn++;
    const turnId=`fixture-turn-${number}-${turn}`,runId=`fixture-run-${number}-${turn}`;
    emit({status:'running',cleanup:'pending',operationBusy:true,foregroundActive:true,turnId,rootTurnId:turnId,runId:null,inputAccepted:false,messages:[]});
    if(scenario==='unknown'){emit({cleanup:'unconfirmed',reason:'Synthetic acknowledgement lost after dispatch.'});throw Error('Synthetic acknowledgement lost after dispatch.');}
    emit({runId,inputAccepted:true});
    if(scenario==='approval'){
     const approvalId=`fixture-approval-${number}-${turn}`,revision=1;
     const choices=[['allow','approved','Allow once'],['deny','denied','Deny once']].map(([choiceId,decision,label])=>({choiceId,decision,label,scope:'once',decisionToken:JSON.stringify({sessionId:state.sessionId,approvalId,sourceIndex:0,choiceId,revision})}));
     emit({status:'blocked',pending:{kind:'approval',sessionId:state.sessionId,approvalId,turnId,revision,currentRequirementId:{approvalId,sourceIndex:0},title:'Synthetic approval',description:'No external action is attached.',availableChoices:choices}});return;
    }
    if(scenario==='question'){
     emit({status:'blocked',pending:{kind:'input',sessionId:state.sessionId,userInputId:`fixture-input-${number}-${turn}`,turnId,revision:1,questions:[{id:'fixture-color',header:'Fixture color',question:'Choose a synthetic color.',selection:{mode:'single'},options:[{label:'Blue'},{label:'Green'}]}]}});return;
    }
    if(scenario==='steer')return;
    if(scenario==='child'){
     emit({status:'completed',cleanup:'confirmed',operationBusy:false,foregroundActive:false,childrenBusy:true,childWorkPending:1,childControlsSupported:true,children:{items:[{itemId:`fixture-child-item-${number}-${turn}`,turnId,kind:'subagent',revision:1,status:'inProgress',controlStatus:'accepted',childSessionId:`fixture-child-session-${number}-${turn}`,label:'Synthetic background child',children:[]}],truncated:false},messages:[{id:`fixture-message-${number}-${turn}`,kind:'agentMessage',text:'Synthetic root completed; background child remains.'}]});return;
    }
    emit({messages:[{id:`fixture-message-${number}-${turn}`,kind:'agentMessage',text:'Synthetic stream: first chunk.'}]});
    later(5,()=>finish('Synthetic stream: first chunk. Complete.'));
   },
   async decide(token){const pending=state.pending;if(pending?.kind!=='approval'||!pending.availableChoices.some(row=>row.decisionToken===token))throw Error('Synthetic approval token is stale.');emit({status:'running',pending:null});later(5,()=>finish('Synthetic approval '+(pending.availableChoices.find(row=>row.decisionToken===token).decision==='approved'?'allowed':'denied')+'.'));},
   async answerInput(input){const pending=state.pending;if(pending?.kind!=='input'||input.sessionId!==pending.sessionId||input.userInputId!==pending.userInputId||input.turnId!==pending.turnId||input.revision!==pending.revision)throw Error('Synthetic question identity is stale.');if(input.operation==='engage')return;if(!['answer','cancel'].includes(input.operation))throw Error('Unsupported synthetic question response.');if(input.operation==='answer'&&(input.answers?.length!==1||input.answers[0]?.questionId!=='fixture-color'||!['Blue','Green'].includes(input.answers[0]?.selectedLabel)||input.answers[0]?.freeText!==undefined))throw Error('Synthetic answer must select one offered label.');emit({inputResponse:{commandId:`fixture-input-command-${number}-${turn}`,sessionId:pending.sessionId,userInputId:pending.userInputId,turnId:pending.turnId,prompt:pending,operation:input.operation,status:'accepted',submittedAnswers:input.answers??[]},status:'running',pending:null});later(5,()=>finish(input.operation==='answer'?'Synthetic answer: '+input.answers[0].selectedLabel+'.':'Synthetic question cancelled.'));},
   async steer(input){if(!state.steeringSupported||state.status!=='running'||input.expectedTurnId!==state.turnId)throw Error('Synthetic turn changed.');emit({steering:{status:'accepted',commandId:`fixture-steer-${number}-${turn}`,turnId:input.expectedTurnId}});later(5,()=>finish('Synthetic steering accepted.'));},
   async childControl(input){const child=state.children?.items?.[0];if(input.action!=='stop'||input.sessionId!==state.sessionId||input.itemId!==child?.itemId||input.revision!==child.revision||!state.childrenBusy)throw Error('Synthetic child identity or action is unavailable.');emit({childrenBusy:false,childWorkPending:0,children:{items:[{...child,revision:2,status:'cancelled',controlStatus:'stopped'}],truncated:false},childReceipts:[{commandId:`fixture-child-stop-${number}-${turn}`,sessionId:input.sessionId,itemId:input.itemId,revision:input.revision,action:'stop',status:'accepted'}]});if(state.status==='completed'&&state.cleanup==='confirmed'&&!state.childrenBusy)dispatched=false;},
  };
 };
 return()=>createCodeRuntime({execFactory:makeRuntime,mspFactory:makeRuntime});
}
