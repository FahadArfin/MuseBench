// Inert stdio peer for the Windows Job. No extra processes, accounts or network.
const assert=require('node:assert/strict'),path=require('node:path'),readline=require('node:readline');
assert.deepEqual(process.argv.slice(2),['--disable-sandbox','-c','hooks={}','-c','managed_hooks_path=null','-c','tools.web_fetch.enabled=false']);
const billingMode='FIXTURE_MODE';
const billingAccount=billingMode.startsWith('billing-')&&billingMode!=='billing-api-child';
const billingApi=billingMode==='billing-api-child';
const mode=billingMode==='billing-account-primary'?'primary-turn':billingMode.startsWith('billing-')?'child-work':billingMode;
let payerReads=0,payerUses=0;
if(billingAccount)assert.equal(process.env.META_API_KEY,undefined);
if(billingApi)assert.equal(process.env.META_API_KEY,'fixture-only-key-0001');
const payer=()=>{if(billingAccount)assert.equal(++payerUses,payerReads);if(billingApi)assert.equal(payerReads,0);};
const parent='owned-parent',child='observed-child',native='private-subagent';
const session={sessionId:parent,workspaceRoot:process.cwd(),status:'idle',activeTurnId:null,providerId:'meta',modelId:'fixture',
 approvalMode:{mode:'onRequest'},permissionState:{profileId:':ask-me',reviewerAuthority:'human',reviewerAttached:false,
 axes:{filesystem:'sandboxed',network:'restricted',approval:'onRequest',reviewer:'human'}}};
const item={itemId:'parent-item',revision:7,kind:'subagent',status:'completed',controlStatus:'resultReady',subagentId:native,childSessionId:child};
const switchMode=['primary-switch-model','primary-switch-model-lost'].includes(mode);
let switches=0,modelReadBack=false;
const primaryMode=switchMode||['primary-turn','primary-tool-activity','primary-turn-media','primary-turn-media-image-only','primary-turn-lost','primary-turn-report','primary-turn-late-report','primary-turn-partial-lost'].includes(mode);
let primaryCount=0,releasePrimary=null;
const forkMode=['fork-ready','fork-lost-leave','fork-late-create'].includes(mode);
const forkHistory=['fork-turn-one','fork-turn-two'].flatMap((turnId,i)=>[
 {itemId:'user-'+i,kind:'userMessage',revision:1,status:'completed',turnId,text:'Question '+i},
 {itemId:'assistant-'+i,kind:'agentMessage',revision:1,status:'completed',turnId,text:'Answer 🟣 '+i}]);
let nativeFork=null,forkCut=null;
const forkView=(s,rows)=>({session:s,viewCursor:'stable-view',pendingRequests:[],queuedInputs:[],history:{mode:'inline',items:rows}});
const commands=new Set();
const multipleQuestions=mode==='pending-questions';
const resumedPending=multipleQuestions||mode==='pending-resume';
const steering=mode==='steering';
const compact=mode==='compaction';
const restoredMode=['restored-observe-complete','restored-observe-cancel','restored-observe-lost'].includes(mode);
const resumedAssistant={kind:'agentMessage',itemId:'resumed-answer',turnId:'owned-turn',status:'inProgress',revision:1,text:'Resumed Ω'};
let restoredStep=0;
const queueMode=mode==='restored-queue';let queueStep=0;
const usageMode=mode==='context-usage';let usageStep=0;
const contextItem={kind:'compaction',itemId:'old-context',turnId:'owned-turn',trigger:'manual',status:'completed',outcome:'compacted',revision:1};
let compacts=0;
const childWork=mode==='child-work';
if(resumedPending||childWork||steering||compact||restoredMode){session.status='running';session.activeTurnId='owned-turn';}
const workRows=[
 {...item,itemId:'chat-item',turnId:'owned-turn',status:'inProgress',controlStatus:'running',subagentId:'discuss'},
 {...item,itemId:'result-item',turnId:'owned-turn',subagentId:'result'},
 {...item,itemId:'closed-item',turnId:'owned-turn',controlStatus:'closed',subagentId:'reopen'},
 {...item,itemId:'group-owned',turnId:'owned-turn',controlStatus:'closed',subagentId:'step-one'},
 {kind:'workflow',itemId:'workflow-item',turnId:'owned-turn',revision:7,status:'inProgress',workflowRunId:'workflow-native',children:[
  {childId:'step-one',attempt:1,status:'terminal',terminal:'failed'},{childId:'step-one',attempt:2,status:'running'},
  {childId:'step-two',attempt:1,status:'scheduled'}]}
];
const requests=new Set();
const deliver=(id,method,params)=>{
 requests.add(id);
 console.log(JSON.stringify({jsonrpc:'2.0',id,method,params}));
};
const notice=(method,params)=>console.log(JSON.stringify({jsonrpc:'2.0',method,params}));
const offered={sessionId:parent,turnId:'owned-turn',approvalId:'approval-one',toolName:'read_file',subject:{kind:'read',path:'report.txt'},rawArgs:'{"path":"report.txt"}',
 currentRequirementId:{approvalId:'approval-one',sourceIndex:0},availableChoices:[
 {choiceId:'allow',decision:'approved',scope:'once',label:'Allow once'},{choiceId:'deny',decision:'denied',scope:'once',label:'Deny'},
 {choiceId:'abort',decision:'abort',scope:'once',label:'Abort'},{choiceId:'always',decision:'approved',scope:'localPersistent',label:'Always allow'}]};
const question=id=>({sessionId:parent,turnId:'owned-turn',userInputId:id,questions:[{id:'color',header:'Color',
 question:'Which color should the report use?',options:[{label:'Blue'},{label:'Green'}],selection:{mode:'single'}}]});

const controls=[item,{...item,itemId:'run-item',subagentId:'running-id',status:'inProgress',controlStatus:'running'}, {...item,itemId:'start-item',subagentId:'starting-id',status:'inProgress',controlStatus:'starting',workflowRunId:'owned-workflow'}];
const engaged=new Set();
let opened=false,verified=false,initialized=false,command,reads=0,accessChecks=0;
readline.createInterface({input:process.stdin}).on('line',s=>{
 const x=JSON.parse(s),send=result=>console.log(JSON.stringify({jsonrpc:'2.0',id:x.id,result}));
 if(!x.method){assert.ok(requests.delete(x.id));assert.deepEqual(x,{jsonrpc:'2.0',id:x.id,result:{}});return;}
 switch(x.method){
 case 'account/read':assert.ok(billingAccount&&verified);assert.match(x.id,/^native-payer-[0-9a-f]{32}$/);assert.deepEqual(x.params,{});payerReads++;
  if(billingMode==='billing-lost-child')return process.exit(7);
  return send({state:billingMode==='billing-stale-child'&&payerReads>1?'apiKey':'accountLogin'});
 case 'initialize':assert.equal(x.id,1);return send({experimentalApi:true,grantedCapabilities:['sessionMcp'],museHome:'fixture',
 platformFamily:'windows',platformOs:'windows',sandboxAvailability:'available',schema:{version:1,fingerprint:'FIXTURE_FINGERPRINT'},serverInfo:{name:'inert',version:['project-roster','project-roster-start'].includes(mode)?'FIXTURE_VERSION':'1.4.14'},userAgent:'inert'});
 case 'initialized':return assert.deepEqual(x,{jsonrpc:'2.0',method:'initialized'});
 case 'permissionProfile/list':initialized=true;return send({profiles:[{profileId:':ask-me',reviewerAuthority:'human',available:true}]});
 case 'session/start':case 'session/resume':{
  assert.ok(initialized&&!opened);opened=true;command=x.params.commandId;commands.add(command);assert.match(command,/^[0-9a-f-]{36}$/);
  const web=x.params.config.mcpServers.musebench_web;assert.deepEqual(web,{command:path.join(process.cwd(),'MuseBenchPilot.exe'),args:['--native-public-web-stdio'],env:{},transport:'stdio',framing:'lineDelimitedJson',mode:'required'});
  if(!['start','project-roster-start'].includes(mode)){assert.equal(x.method,'session/resume');assert.equal(x.params.sessionId,parent);assert.equal(x.params.excludeItems,false);assert.equal(x.params.history,'snapshot');
   if(resumedPending){
    send({session,viewCursor:'restored',commandId:command,pendingRequests:[
     {kind:'approval',approvalId:'approval-one',viewCursor:'old-a'},{kind:'userInput',userInputId:'question-one',viewCursor:'old-q'},
     ...(multipleQuestions?[{kind:'userInput',userInputId:'question-two',viewCursor:'old-q2'}]:[])],history:{mode:'inline',items:[]}});
    deliver(501,'approval/request',offered);
    deliver(502,'userInput/request',question('question-one'));
    if(multipleQuestions)deliver(505,'userInput/request',{...question('question-two'),questions:[{
     id:'language',header:'Language',question:'Which language?',options:[{label:'French'},{label:'English'}],selection:{mode:'single'}}]});
    return;
   }
   if(queueMode) {
    return send({session,viewCursor:'restored',pendingRequests:[],history:{mode:'snapshot',snapshot:{schemaVersion:1,viewCursor:'restored',
     state:{sessionId:parent,status:'idle',activeTurn:null,queuedTurns:[{turnId:'q1',commandId:'submit1',displayText:'Queued'}],items:[]}}}});
   }
   if(usageMode) {
    return send({session,viewCursor:'restored',pendingRequests:[],history:{mode:'snapshot',snapshot:{schemaVersion:1,viewCursor:'restored',
     state:{sessionId:parent,status:'idle',activeTurn:null,queuedTurns:[],items:[],contextUsage:{usedTokens:41,windowTokens:200,pressure:'normal'}}}}});
   }
   return send({session,viewCursor:'restored',pendingRequests:[],history:{mode:'inline',items:restoredMode?[resumedAssistant]:forkMode?forkHistory:compact?[contextItem]:childWork?workRows:mode==='controls'?controls:[item]}});}
  assert.equal(x.method,'session/start');assert.equal(x.params.workspaceRoot,process.cwd());assert.equal(x.params.permissionProfile,':ask-me');assert.equal(x.params.approvalMode,'onRequest');
  return send({session,viewCursor:'',commandId:command});
 }
 case 'session/read':{
  assert.ok(opened);
  if(!verified){assert.deepEqual(x.params,{sessionId:parent});verified=true;send({session});
   if(compact)setTimeout(()=>console.log(JSON.stringify({jsonrpc:'2.0',method:'turn/completed',params:{sessionId:parent,turnId:'owned-turn',terminal:'completed',viewCursor:'root-terminal'}})),250);
   if(mode==='start')setTimeout(()=>console.log(JSON.stringify({jsonrpc:'2.0',method:'item/completed',params:{sessionId:parent,item}})),60);
   return;}
  if(primaryMode||restoredMode){assert.deepEqual(x.params,{sessionId:parent});if(switchMode&&switches)modelReadBack=true;return send({session});}
  if(mode==='access-drift'){
   assert.deepEqual(x.params,{sessionId:parent});
   const current=structuredClone(session);accessChecks++;
   if(accessChecks===1){current.status='running';current.activeTurnId='new-turn';}
   else if(accessChecks===3)current.permissionState.reviewerAuthority='automated';
   else assert.equal(accessChecks,2);
   return send({session:current});
  }
  if(mode==='ack-then-lost'&&x.params.sessionId===parent){assert.deepEqual(x.params,{sessionId:parent});return send({session});}
  if(forkMode){
   assert.deepEqual(x.params,{sessionId:x.params.sessionId,excludeItems:false});
   if(x.params.sessionId===parent)return send(forkView(session,forkHistory));
   assert.equal(x.params.sessionId,nativeFork.sessionId);return send(forkView(nativeFork,forkCut));
  }
  assert.deepEqual(x.params,{sessionId:child,excludeItems:false});
  if(mode==='ack-then-lost'){
   const items=Array.from({length:104},(_,i)=>({itemId:'history-'+i,kind:'agentMessage',status:'completed',text:'Observed child message '+i,recordedAt:'2026-11-05T03:04:05.67891+01:30',raw:'private child payload'}));
   items[0]={itemId:'history-103',kind:'agentMessage',text:'Obsolete duplicate'};
   items[2]={itemId:'history-2',kind:'toolCall',tool:'read',visibleOutput:'Visible child output',outputRef:'private tool reference'};
   items[4].text='🟣'.repeat(4050);
   return send({session:{sessionId:child,kind:'subagent',parentSessionId:parent,status:'completed',modelId:'test-model',providerId:'meta',workspaceRoot:'private-path'},
    viewCursor:'child-cursor',history:{mode:'anchoredSnapshot',snapshot:{schemaVersion:1,viewCursor:'child-cursor',state:{items,tokenUsage:{promptTokens:3,outputTokens:7,totalTokens:10}}}},
    worktree:{baseCommit:'original-base',headCommit:'original-head',cleanupState:'retained',worktreeRoot:'private-worktree',parentDirtyExcluded:true}});
  }
  return send({session:{sessionId:child,kind:'subagent',parentSessionId:parent,status:'completed',workspaceRoot:'private-path'},
   history:{mode:'inline',items:[{itemId:'last',kind:'agentMessage',text:'Saved output 🌙',raw:'private'}]}});
 }
 case 'session/setModel':{
  assert.ok(switchMode&&verified); assert.equal(++switches,1);assert.equal(session.activeTurnId,null);
  const {commandId}=x.params;assert.match(commandId,/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i);
  assert.ok(!commands.has(commandId));commands.add(commandId);
  assert.deepEqual(x.params,{sessionId:parent,model:{modelId:'fixture-alternate',providerId:'meta'},commandId});
  session.modelId='fixture-alternate';
  if(mode==='primary-switch-model-lost')return process.exit(0);
  return send({commandId,status:'accepted'});
 }
 case 'turn/start':{
  payer();
  assert.ok(primaryMode && verified);
  const {sessionId,input,reasoningEffort,commandId}=x.params;
  assert.deepEqual(Object.keys(x.params).sort(),['sessionId','input','reasoningEffort','commandId'].sort());
  assert.equal(sessionId,parent);assert.equal(session.activeTurnId,null);
  assert.match(commandId,/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i);
  assert.ok(!commands.has(commandId));commands.add(commandId);
  const media=mode==='primary-turn-media'||mode==='primary-turn-media-image-only';
  if(switchMode){assert.ok(switches===1&&modelReadBack);assert.equal(session.modelId,'fixture-alternate');}
  assert.equal(reasoningEffort,switchMode?'medium':'high');assert.equal(input.length,media?2:1);
  assert.deepEqual(Object.keys(input[0]).sort(),['text','type']);assert.equal(input[0].type,'text');
  let answer='Retained follow-up complete Ω.';
  if(media){
   const sha=bytes=>require('node:crypto').createHash('sha256').update(bytes).digest('hex');
   assert.deepEqual(Object.keys(input[1]).sort(),['base64Data','mediaType','type']);
   assert.equal(input[1].type,'image');assert.equal(input[1].mediaType,'image/png');
   const bytes=Buffer.from(input[1].base64Data,'base64');
   assert.equal(bytes.toString('base64'),input[1].base64Data);
   assert.equal(sha(bytes),'87a371d486e7523571b77dbeec91a0ac0dd083e6d5f36444cdc51a71a491676f');
   if(mode==='primary-turn-media')assert.ok(input[0].text.includes('Increase the contrast Ω.'));
   else assert.ok(input[0].text.includes('Please address the feedback on the annotated images.'));
   assert.ok(input[0].text.endsWith('1. (x: 37.5%, y: 37.5%) Keep the marker visible Ω.'));
   answer+=' '+sha(input[0].text);
  }else assert.ok(input[0].text.endsWith('Review the saved project note Ω.'));
  if(mode==='primary-turn-lost')return process.exit(0);
  const n=++primaryCount,turnId=n===1?'owned-primary-turn':'owned-primary-turn-'+n;
  const itemId=n===1?'owned-assistant-item':'owned-assistant-item-'+n;
  const update=(method,cursor,body)=>notice(method,{sessionId:parent,viewCursor:cursor+'-'+n,...body});
  session.activeTurnId=turnId;session.status='running';
  update('turn/started','begin',{turnId,commandId});
  if(mode==='primary-turn') {
   const record={id:'model-backoff',sequence:17};
   const observation={turnId,attempt:1,nextAttempt:2,maxAttempts:3,retryDelayMs:1500,errorKind:'private provider kind',
    sourceRange:{stream:{kind:'session',id:parent},first:record,last:record}};
   update('turn/modelRetryScheduled','model-retry',observation);
  }
  send({commandId,status:'accepted',disposition:'started',startedNewTurn:true,turnId});
  const complete=foreground=>{
   update('item/started','start',{item:{itemId,kind:'agentMessage',turnId:foreground,status:'inProgress',revision:1,text:''}});
   update('item/delta','delta',{itemId,turnId:foreground,field:'text',delta:'Retained follow-up '});
   update('item/completed','complete',{item:{itemId,kind:'agentMessage',turnId:foreground,status:'completed',revision:2,text:answer}});
   session.activeTurnId=null;session.status='idle';
   update('turn/completed','terminal',{turnId:foreground,terminal:'completed'});
  };
  releasePrimary=()=>{
   if(mode==='primary-tool-activity'){
    const tool=(item,suffix)=>update(item.status==='completed'?'item/completed':item.revision===1?'item/started':'item/updated','tool-'+suffix,{item});
    const read={itemId:'owned-tool-1',kind:'toolCall',turnId,status:'inProgress',revision:1,
     tool:'read_file',callId:'public-call',args:JSON.stringify({path:'notes/  Ω.md',unused:'private-argument-marker'}),visibleOutput:''};
    tool(read,'read-start');
    tool({...read,itemId:'foreign-tool',turnId:'another-root',visibleOutput:'private-foreign-marker'},'foreign');
    tool({...read,revision:2,status:'completed',visibleOutput:'Visible Ω '+'.'.repeat(6005)},'read-done');
    tool({...read,statusLine:'private-stale-marker'},'out-of-order');
    for(let i=2;i<=9;i++)tool({...read,itemId:'owned-tool-'+i,tool:'grep',callId:'search-'+i,
     args:JSON.stringify({query:'line '+i}),visibleOutput:'match '+i,status:'completed'},'search-'+i);
    tool({...read,itemId:'waiting-tool',tool:'edit_file',held:true,args:'{}'},'waiting');
    releasePrimary=()=>complete(turnId);
    return;
   }
   if(mode==='primary-turn-partial-lost'){
    const itemId='owned-partial-item';
    update('item/started','partial-start',{item:{itemId,kind:'agentMessage',turnId,status:'inProgress',revision:1,text:'Verified '}});
    update('item/delta','partial-delta',{itemId,turnId,field:'text',delta:'partial Ω.'});
    releasePrimary=()=>process.exit(7);
    return;
   }
   const late=mode==='primary-turn-late-report';
   if(!late&&mode!=='primary-turn-report')return complete(turnId);
   const task={itemId:'owned-reporting-child',kind:'subagent',turnId,status:'inProgress',revision:1,
    subagentId:'reporting-child',childSessionId:'reporting-session',controlStatus:'running'};
   update('item/started','child-start',{item:task});
   const ready=()=>update('item/updated','child-ready',{item:{...task,revision:2,controlStatus:'resultReady',result:{summary:'Child result'}}});
   if(late)ready();
   session.activeTurnId=null;session.status=late?'idle':'running';
   update('turn/completed','root-terminal',{turnId,terminal:'completed'});
   if(!late)ready();
   releasePrimary=()=>{
    const foreground='owned-child-report';session.activeTurnId=foreground;session.status='running';
    update('turn/started','child-report',{turnId:foreground,commandId:foreground});
    releasePrimary=()=>complete(foreground);
   };
  };return;
 }
 case 'model/list':assert.ok(verified);assert.deepEqual(x.params,{sessionId:parent});
  if(primaryMode||restoredMode||usageMode||queueMode){const release=releasePrimary;releasePrimary=null;
   send({providerId:'meta',profileId:null,source:'configCatalog',models:[{providerId:'meta',profileId:null,
   modelId:'fixture',displayLabel:'Fixture native model',description:null,cost:null,contextLimit:null,outputLimit:null,releaseDate:null,
   isActive:session.modelId==='fixture',isDefault:true,variants:['high'],defaultReasoningEffort:'high'},...(switchMode?[{providerId:'meta',profileId:null,
   modelId:'fixture-alternate',displayLabel:'Alternate fixture model',description:null,cost:null,contextLimit:null,outputLimit:null,releaseDate:null,
   isActive:session.modelId==='fixture-alternate',isDefault:false,variants:['high','medium'],defaultReasoningEffort:'high'}]:[])]});
   if(queueMode){
    const publish=(method,viewCursor,body)=>notice(method,{sessionId:parent,viewCursor,...body});
    const ref={turnId:'q1',commandId:'submit1'};
    if(++queueStep===1){
     publish('turn/started','queue-start',ref);
     publish('turn/retracted','queue-retracted',{...ref,outcome:'declined'});
    }else if(queueStep===2){
     const item={itemId:'queue-answer',kind:'agentMessage',turnId:'q1',status:'inProgress',revision:1,text:''};
     publish('item/started','queue-item',{item});
     publish('item/delta','queue-delta',{itemId:item.itemId,delta:'Queue'});
     publish('item/completed','queue-final',{item:{...item,status:'completed',revision:2,text:'Queue answer'}});
     publish('turn/completed','queue-terminal',{turnId:'q1',terminal:'completed'});
    }
   }
   if(usageMode){
    const n=++usageStep,position={id:'native-usage-'+n,sequence:n};
    const params={sessionId:parent,viewCursor:'usage-'+n,usedTokens:n===1?137:169,windowTokens:200,pressure:n===1?'warning':'blocked',
      sourceRange:{stream:{id:parent,kind:'session'},first:position,last:position}};
    // A valid wire shape with an inverted original source range cannot replace an existing reading.
    if(n===2)params.sourceRange.last={id:'invalid',sequence:0};
    notice('session/contextUsage',params);
   }
   if(restoredMode){
    const publish=(method,viewCursor,body)=>notice(method,{sessionId:parent,viewCursor,...body});
    if(++restoredStep===1)publish('item/delta','resumed-delta',{turnId:'owned-turn',itemId:'resumed-answer',field:'text',delta:' continues'});
    else if(restoredStep===2) {
     if(mode==='restored-observe-lost')return process.exit(7);
     publish('item/completed','resumed-item-ended',{item:{...resumedAssistant,status:'completed',revision:2,text:'Resumed Ω complete.'}});
     const terminal=mode==='restored-observe-cancel'?'cancelled':'completed';
     session.activeTurnId=null;session.status='idle';
     publish('turn/completed','resumed-terminal',{turnId:'owned-turn',terminal,...(terminal==='cancelled'?{reason:'User requested cancellation.'}:{})});
    }
   }
   release?.();return;}
  if(mode==='ack-then-lost'){
   const models=Array.from({length:113},(_,n)=>({modelId:'model-'+n,displayLabel:'Model '+n,description:'Verified 🟣 '+n,
    providerId:'meta',profileId:null,cost:null,contextLimit:65536,outputLimit:null,releaseDate:null,isActive:true,
    isDefault:n===0,variants:['low','high'],defaultReasoningEffort:'high'}));
   return send({providerId:'meta',profileId:null,source:'configCatalog',models});
  }
  return send({providerId:'meta',profileId:null,source:'fixtureCatalog',models:[{modelId:'fixture',displayLabel:'Fixture',description:null,providerId:'meta',profileId:null,
    cost:{input:'0',output:'0',cached:'0',currency:null},contextLimit:4096,outputLimit:null,releaseDate:null,isActive:true,isDefault:true,variants:'unknown'}]});
 case 'mcpServer/list':{
  assert.ok(verified);assert.deepEqual(x.params,{sessionId:parent});
  send({servers:[{name:'musebench_web',source:'session',transport:'stdio',oauth:'notSupported',private:'secret'}]});
  if(mode==='primary-turn-report'&&session.activeTurnId==='owned-child-report'){
   assert.ok(!requests.has(505));
   deliver(505,'approval/request',{...offered,turnId:session.activeTurnId});
  }
  return;
 }
 case 'session/compact':{
  assert.ok(compact && verified && !commands.has(x.params.commandId));commands.add(x.params.commandId);
  assert.deepEqual(x.params,{sessionId:parent,turnId:'owned-turn',commandId:x.params.commandId});
  if(++compacts===1){
   const observe=(item,viewCursor)=>console.log(JSON.stringify({jsonrpc:'2.0',method:'item/completed',params:{sessionId:parent,item,viewCursor}}));
   observe({...contextItem,revision:2},'old-revision');
   observe({...contextItem,itemId:'auto',trigger:'auto'},'auto');
   observe({...contextItem,itemId:'new-manual',tokensBefore:200,tokensAfter:100,summarizedThrough:'opaque/cursor'},'final');
   return send({commandId:x.params.commandId,status:'accepted'});
  }
  if(compacts===2) return send({commandId:x.params.commandId,status:'noop',reason:'no_compactable_history'});
  if(compacts===3) return console.log(JSON.stringify({jsonrpc:'2.0',id:x.id,error:{code:-32030,message:'fixture refusal',data:{kind:'rejected'}}}));
  return send({commandId:x.params.commandId,status:'accepted'});
 }
 case 'session/fork':{
  assert.ok(forkMode&&verified&&!nativeFork&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  const cut=x.params.cutPoint?.lastTurnId;
  assert.deepEqual(x.params,{sessionId:parent,commandId:x.params.commandId,excludeItems:false,...(cut?{cutPoint:{lastTurnId:cut}}:{})});
  assert.ok(!cut||['fork-turn-one','fork-turn-two'].includes(cut));
  nativeFork={...session,sessionId:'verified-fork-child',forkedFrom:{sessionId:parent,commandId:x.params.commandId,cutExplicit:!!cut,cutCursor:'native-cut'}};
  forkCut=cut==='fork-turn-one'?forkHistory.slice(0,2):forkHistory;
  if(mode==='fork-late-create'){
   const deadline=Number(require('node:fs').readFileSync('fork-deadline-ms','utf8'));
   assert.ok(Number.isSafeInteger(deadline)&&deadline>0);
   return setTimeout(()=>send(forkView(nativeFork,forkCut)),Math.max(0,deadline+500-Date.now()));
  }
  return send(forkView(nativeFork,forkCut));
 }
 case 'session/leave':{
  assert.ok(forkMode&&verified&&nativeFork&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  assert.deepEqual(x.params,{sessionId:nativeFork.sessionId,commandId:x.params.commandId});
  send({commandId:x.params.commandId,status:'accepted'});
  if(mode==='fork-lost-leave')return setTimeout(()=>process.exit(7),15);
  notice('session/leaveCompleted',{sessionId:nativeFork.sessionId,commandId:x.params.commandId,outcome:'released',viewCursor:'release-cursor'});
  return;
 }
 case 'turn/steer':{
  assert.ok((steering||primaryMode)&&verified&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  const expected=primaryMode?session.activeTurnId:'owned-turn';assert.ok(expected);
  assert.equal(x.params.sessionId,parent);assert.equal(x.params.expectedTurnId,expected);
  assert.ok(Array.isArray(x.params.input)&&x.params.input.length===1);
  const text=x.params.input[0].text;
  assert.ok(typeof text==='string'&&text.trim()&&text.length<=64000);
  assert.deepEqual(x.params,{sessionId:parent,expectedTurnId:expected,commandId:x.params.commandId,input:[{type:'text',text}]});
  if(text.includes('lose this correction'))return process.exit(7);
  if(text.includes('malformed refusal'))return console.log(JSON.stringify({jsonrpc:'2.0',id:x.id,error:{code:-32030,message:'missing kind'}}));
  if(text.includes('reject this correction'))return console.log(JSON.stringify({jsonrpc:'2.0',id:x.id,error:{code:-32030,message:'rejected',data:{kind:'commandRejected'}}}));
  send({commandId:x.params.commandId,turnId:expected,status:'accepted'});
  if(primaryMode && text==='Review continuation controls') {
   deliver(601,'approval/request',{...offered,turnId:expected});
  }
  return;
 }
 case 'approval/decide':{
  assert.ok((resumedPending||primaryMode&&session.activeTurnId)&&verified&&requests.size===0&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  assert.deepEqual(x.params,{sessionId:parent,commandId:x.params.commandId,approvalId:'approval-one',requirementId:offered.currentRequirementId,choiceId:x.params.choiceId});
  assert.ok(['allow','deny','abort'].includes(x.params.choiceId));
  send({approvalId:'approval-one',commandId:x.params.commandId,status:'accepted',terminal:true});
  notice('approval/resolved',{sessionId:parent,approvalId:'approval-one',decidedByCommandId:x.params.commandId,decision:offered.availableChoices.find(c=>c.choiceId===x.params.choiceId).decision});
  return;
 }
 case 'userInput/engaged':
  assert.ok(resumedPending&&verified&&!engaged.has(x.params.userInputId));
  assert.ok(x.params.userInputId==='question-one'||multipleQuestions&&x.params.userInputId==='question-two');
  assert.deepEqual(x,{jsonrpc:'2.0',method:'userInput/engaged',params:{sessionId:parent,userInputId:x.params.userInputId}});
  engaged.add(x.params.userInputId);
  return;
 case 'userInput/answer':case 'userInput/cancel':{
  assert.ok(resumedPending&&verified&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  if(x.params.userInputId==='question-lost')return process.exit(7);
  const answer=x.method==='userInput/answer';
  const id=x.params.userInputId;
  assert.ok(id==='question-one'&&answer||id==='question-cancel'&&!answer);
  assert.deepEqual(x.params,{sessionId:parent,userInputId:id,commandId:x.params.commandId,...(answer?{answers:x.params.answers}:{})});
  send({userInputId:id,commandId:x.params.commandId,status:'accepted'});
  setTimeout(()=>{
   notice('userInput/settled',{sessionId:parent,userInputId:id,decidedByCommandId:x.params.commandId,outcome:answer?'answered':'cancelled',answers:x.params.answers??[]});
   deliver(answer?503:504,'userInput/request',question(answer?'question-cancel':'question-lost'));
  },180);
  return;
 }
 case 'subagent/list':{
  assert.ok(['project-roster','project-roster-start'].includes(mode));assert.ok(verified);assert.deepEqual(x.params,{sessionId:parent});
  const known={subagentId:native,childSessionId:child,agentPath:'fixture/known',controlStatus:'resultReady',resultReady:true,depth:1};
  const other={subagentId:'unobserved',childSessionId:'unobserved-session',agentPath:'fixture/other',controlStatus:'running',resultReady:false,depth:1};
  return send({subagents:++reads===1?[known,other]:[{...other,controlStatus:'closed'}]});
 }
 case 'subagent/sendMessage':case 'subagent/followupTask':case 'subagent/reopen':case 'workflow/childControl':{
  payer();
  assert.ok(childWork&&verified&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
  const bind={sessionId:parent,commandId:x.params.commandId};
  if(x.method==='subagent/sendMessage'){
   assert.equal(x.params.subagentId,'discuss');
   if(x.params.body==='lose this receipt')return process.exit(7);
   assert.deepEqual(x.params,{...bind,subagentId:'discuss',body:'Ordered 🟣 message'});
  }else if(x.method==='subagent/followupTask')assert.deepEqual(x.params,{...bind,subagentId:'result',body:'Reviewed follow-up'});
  else if(x.method==='subagent/reopen')assert.deepEqual(x.params,{...bind,subagentId:'reopen'});
  else{
   const attempt=x.params.action==='retry'?{childId:'step-one',attempt:2,action:'retry'}:{childId:'step-two',attempt:1,action:'skip'};
   assert.deepEqual(x.params,{...bind,workflowRunId:'workflow-native',...attempt});
  }
  return send({commandId:x.params.commandId,status:'accepted'});
 }
 case 'subagent/interrupt':case 'subagent/stop':case 'subagent/close':{
  assert.ok(verified);const action=x.method.split('/')[1];assert.ok(mode==='controls'||mode==='ack-then-lost');
  const extraClose=mode==='ack-then-lost'&&x.params.subagentId==='additional-result';
  const expected={interrupt:'running-id',stop:'starting-id',close:extraClose?'additional-result':native}[action];
  assert.deepEqual(x.params,{sessionId:parent,subagentId:expected,commandId:x.params.commandId,reason:'Requested from MuseBench child controls'});
  assert.ok(!commands.has(x.params.commandId));commands.add(x.params.commandId);
  send({commandId:x.params.commandId,status:'accepted'});
  if(mode==='ack-then-lost'&&action==='close'&&!extraClose){
   for(const current of [...controls.slice(1),{...item,itemId:'second-result',subagentId:'additional-result'},
    {...item,itemId:'public-result',subagentId:'consumable-result'}]){
    notice('item/updated',{sessionId:parent,item:current});
   }
  }
  return;
 }
 case 'subagent/readResult':
  if(mode==='ack-then-lost'&&x.params.subagentId==='consumable-result'){
   assert.ok(verified&&!commands.has(x.params.commandId));commands.add(x.params.commandId);
   assert.deepEqual(x.params,{sessionId:parent,subagentId:'consumable-result',commandId:x.params.commandId});
   return send({commandId:x.params.commandId,status:'accepted'});
  }
  assert.ok(verified);reads++;assert.ok(reads<=(mode==='ack-then-lost'?2:1));assert.equal(x.params.sessionId,parent);assert.equal(x.params.subagentId,native);assert.ok(!commands.has(x.params.commandId));commands.add(x.params.commandId);
  if(mode==='lost'||mode==='ack-then-lost'&&reads===2)return process.exit(7);
  return send({commandId:x.params.commandId,status:'accepted'});
 default:throw Error('unexpected method');
 }
});
