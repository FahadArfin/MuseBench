// Finite private local-fixture probe. Binding comes only from the current owner.
(()=>{
 const b=__BINDING__,key='__musebenchMeasurementPersonal',selector='textarea[data-hatch-composer-prehydration-input],[contenteditable="true"]';
 const e=document.querySelector(selector),sourceHash=document.querySelector('meta[name="musebench-fixture-source-sha256"]')?.content??null;
 let s=globalThis[key];
 const changedAction=!s||s.actionId!==b.actionId;
 const changedBinding=!!s&&!changedAction&&(s.viewId!==b.viewId||s.epoch!==b.epoch||s.accountGeneration!==b.accountGeneration||s.inputSerial!==b.inputSerial);
 if(changedBinding){s.invalidated=true;s.update=null;}
 if(b.arm&&(changedAction||(!changedBinding&&s.element!==e&&!s.event&&!s.invalidated))){
  if(s?.listener)document.removeEventListener('input',s.listener,true);
  if(s?.focusLoss)document.removeEventListener('focusout',s.focusLoss,true);
  s?.observer?.disconnect();
  s={actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,accountGeneration:b.accountGeneration,inputSerial:b.inputSerial,element:e,event:null,update:null,invalidated:false};globalThis[key]=s;
 }
 const current=()=>!!s&&!s.invalidated&&globalThis[key]===s&&s.actionId===b.actionId&&s.viewId===b.viewId&&s.epoch===b.epoch&&s.accountGeneration===b.accountGeneration&&s.inputSerial===b.inputSerial&&s.element===e&&!!e?.isConnected&&document.querySelector(selector)===e;
 const text=()=>e?('value' in e?e.value:e.textContent??''):'';
 if(b.arm&&e&&current()&&!s.listener){
  s.listener=event=>{
   if(event.target===e){if(s.event)s.invalidated=true;s.update=null;}
   if(!event.isTrusted||event.target!==e||document.activeElement!==e||!document.hasFocus()||!current())return;
   const value=text();if(value!==b.expected)return;
   const eventIdentity={value};s.event=eventIdentity;
   requestAnimationFrame(()=>requestAnimationFrame(()=>{
    if(!current()||s.event!==eventIdentity||document.activeElement!==e||!document.hasFocus()||text()!==value)return;
    s.update={actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,accountGeneration:b.accountGeneration,inputSerial:b.inputSerial,text:value,trusted:true,committed:true};
   }));
  };
  s.focusLoss=event=>{if(event.target===e&&s.event)s.invalidated=true;};
  document.addEventListener('input',s.listener,true);document.addEventListener('focusout',s.focusLoss,true);
  if(typeof MutationObserver==='function'){s.observer=new MutationObserver(()=>{if(s.event&&!current())s.invalidated=true;});s.observer.observe(document.documentElement,{childList:true,subtree:true});}
  e.focus();
 }
 if(s?.update&&text()!==s.update.text){s.invalidated=true;s.update=null;}
 const childCurrent=current(),focused=childCurrent&&document.activeElement===e&&document.hasFocus();
 const editable=childCurrent&&!e.disabled&&!e.readOnly,visible=childCurrent&&!!e.getClientRects().length;
 return {actionId:b.actionId,viewId:b.viewId,epoch:b.epoch,accountGeneration:b.accountGeneration,inputSerial:b.inputSerial,sourceHash,listenerArmed:!!s?.listener&&childCurrent,currentElement:childCurrent,focused,editable,visible,text:text(),update:focused&&editable&&visible&&s.update?.text===b.expected?s.update:null};
})()
