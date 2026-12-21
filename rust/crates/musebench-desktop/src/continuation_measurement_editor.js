// Private literal probe, bound to one validated action and current owned editor.
(()=>{
 const b=__BINDING__,key='__musebenchMeasurementEditor',labels={design:'Design',image:'Image',slides:'Presentation',document:'Document',video:'Video',motion:'Motion'};
 const e=document.querySelector(`input[aria-label="${labels[b.kind]} title"]`), owner=e?.closest('main.editor-shell');
 let s=globalThis[key];
 if(b.verify){
  const currentElement=!!s&&!s.invalidated&&s.actionId===b.actionId&&s.viewId===b.viewId&&s.epoch===b.epoch&&s.inputSerial===b.inputSerial&&s.element===e&&!!e?.isConnected&&e.closest('main.editor-shell')===owner&&owner?.dataset.editorViewId===b.viewId&&Number(owner?.dataset.editorNavigationEpoch)===b.epoch;
  return {actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,inputSerial:b.inputSerial,editSequence:Number(owner?.dataset.editorEditSequence),revision:Number(owner?.dataset.editorRevision),currentElement,focused:currentElement&&document.activeElement===e&&document.hasFocus(),editable:currentElement&&!e.disabled&&!e.readOnly,visible:currentElement&&!!e.getClientRects().length};
 }
 if(!s||s.actionId!==b.actionId||s.viewId!==b.viewId||s.epoch!==b.epoch||(s.element!==e&&!s.event&&!s.invoked&&!s.invalidated)){
  if(s?.listener)document.removeEventListener('input',s.listener,true);
  if(s?.commandListener)document.removeEventListener('click',s.commandListener,true);
  if(s?.commandBlur)window.removeEventListener('blur',s.commandBlur,true);
  s?.commandObserver?.disconnect();
  if(s?.focusLoss)document.removeEventListener('focusout',s.focusLoss,true);
  s?.observer?.disconnect();
  s={actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,operation:b.operation,inputSerial:b.inputSerial,commandMode:b.commandMode,commandSerial:b.commandSerial,element:e,update:null,invoked:false,invalidated:false,commandConsumed:false,commandEvidence:false,commandIssued:false,commandPremature:false};globalThis[key]=s;
 }
 const current=()=>globalThis[key]===s&&!s.invalidated&&s.element===e&&e?.isConnected&&e.closest('main.editor-shell')===owner&&owner?.dataset.editorViewId===b.viewId&&Number(owner?.dataset.editorNavigationEpoch)===b.epoch;
 if(b.operation==='title'&&!s.listener&&e&&current()){
  s.listener=event=>{
   if(!event.isTrusted||event.target!==e||document.activeElement!==e||!document.hasFocus()||!current())return;
   const seq=Number(owner.dataset.editorEditSequence),revision=Number(owner.dataset.editorRevision),text=e.value;
   if(seq!==b.editSequence||revision!==b.revision||text!==b.expected)return;
   const identity={seq,revision,text,started:performance.now()};s.event=identity;
   const observe=()=>{
    if(!current()||s.event!==identity||performance.now()-identity.started>10000||document.activeElement!==e||!document.hasFocus())return;
    const next=Number(owner.dataset.editorEditSequence),retention=owner.dataset.editorRetentionState;
    if(next>seq+1||retention==='unknown')return;
    if(next!==seq+1||e.value!==text||document.querySelector('section[aria-busy="true"]')||(owner.dataset.editorHostRetained==='true'&&!['retained','idle'].includes(retention))){requestAnimationFrame(observe);return;}
    s.update={actionId:b.actionId,inputSerial:b.inputSerial,viewId:b.viewId,epoch:b.epoch,revision,editSequence:next,text,trusted:true,committed:true};
   };requestAnimationFrame(observe);
  };
  s.focusLoss=event=>{if(event.type==='focusout'&&event.target===e&&s.event)s.invalidated=true;};
  document.addEventListener('focusout',s.focusLoss,true);
  if(typeof MutationObserver==='function'){
   s.observer=new MutationObserver(()=>{if(s.event&&(!e.isConnected||document.querySelector(`input[aria-label="${labels[b.kind]} title"]`)!==e))s.invalidated=true;});
   s.observer.observe(document.documentElement,{childList:true,subtree:true});
  }
  document.addEventListener('input',s.listener,true);e.focus();e.select();
 }
 const trustedCommand=b.commandMode==='trusted'&&b.operation!=='title';
 const commandBinding=trustedCommand&&s.commandMode==='trusted'&&s.operation===b.operation&&Number.isSafeInteger(b.commandSerial)&&b.commandSerial>0&&s.commandSerial===b.commandSerial&&s.inputSerial===b.inputSerial;
 const issueGate=commandBinding&&b.commandRequireIssue===true;
 if(issueGate&&b.commandIssued===true&&!s.commandPremature)s.commandIssued=true;
 if(commandBinding&&!s.commandListener&&!s.commandConsumed&&e&&current()){
  const label={undo:'Undo',redo:'Redo',save:'Save'}[b.operation],button=[...document.querySelectorAll('button')].find(x=>x.textContent===label);
  if(button&&!button.disabled&&button.isConnected&&button.closest('main.editor-shell')===owner&&button.getClientRects().length){
   s.commandButton=button;
   s.commandListener=event=>{
    const target=event.target===button?button:event.target?.closest?.('button');
    if(!event.isTrusted||target!==button||!document.hasFocus()||!current()||!button.isConnected||button.disabled||button.closest('main.editor-shell')!==owner||!button.getClientRects().length||s.commandConsumed||s.commandEvidence)return;
    if(issueGate&&!s.commandIssued){s.commandPremature=true;s.invalidated=true;return;}
    s.commandEvidence=true;
   };
   s.commandBlur=event=>{if(event.target===window){s.invalidated=true;s.commandEvidence=false;}};
   window.addEventListener('blur',s.commandBlur,true);
   if(typeof MutationObserver==='function'){
    s.commandObserver=new MutationObserver(records=>{if(records.some(r=>r.type==='attributes'||[...r.removedNodes].some(n=>n===e||n===button||n.contains?.(e)||n.contains?.(button)))){s.invalidated=true;s.commandEvidence=false;}});
    s.commandObserver.observe(owner,{attributes:true,attributeFilter:['data-editor-view-id','data-editor-navigation-epoch']});
    s.commandObserver.observe(document.documentElement,{childList:true,subtree:true});
   }
   document.addEventListener('click',s.commandListener,true);
  }
 }
 if(commandBinding&&s.commandListener&&(!current()||!document.hasFocus()||!s.commandButton?.isConnected||s.commandButton.disabled||s.commandButton.closest('main.editor-shell')!==owner||!s.commandButton.getClientRects().length)){s.invalidated=true;s.commandEvidence=false;}
 const commandArmed=!!(commandBinding&&s.commandListener&&!s.commandConsumed&&current()&&document.hasFocus()&&s.commandButton?.isConnected&&!s.commandButton.disabled&&s.commandButton.closest('main.editor-shell')===owner&&s.commandButton.getClientRects().length);
 const commandTrusted=!!(commandArmed&&s.commandEvidence);
 if(commandTrusted){s.commandConsumed=true;document.removeEventListener('click',s.commandListener,true);window.removeEventListener('blur',s.commandBlur,true);s.commandObserver?.disconnect();s.commandListener=null;}
 if(b.commandMode!=='trusted'&&b.operation!=='title'&&!s.invoked&&e&&current()&&!document.querySelector('section[aria-busy="true"]')){
  const label={undo:'Undo',redo:'Redo',save:'Save'}[b.operation],button=[...document.querySelectorAll('button')].find(x=>x.textContent===label);
  if(button&&!button.disabled){s.invoked=true;button.click();}
 }
 const childCurrent=current()&&document.activeElement===e&&document.hasFocus()&&!e.disabled&&!e.readOnly&&!!e.getClientRects().length;
 return {actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,inputSerial:s.inputSerial,operation:b.operation,commandArmed,commandTrusted,commandIssueGate:issueGate,commandActivated:s.commandIssued,commandPremature:s.commandPremature,commandSerial:commandBinding?s.commandSerial:null,listenerArmed:b.operation==='title'&&!!s.listener&&s.inputSerial===b.inputSerial&&current(),invoked:s.invoked,update:childCurrent?s.update:null,focused:!!e&&document.activeElement===e&&document.hasFocus(),editable:!!e&&!e.disabled&&!e.readOnly,visible:!!e&&!!e.getClientRects().length,text:e?.value??''};
})()
