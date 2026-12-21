// Private literal fixture probe. The native owner substitutes only its validated
// document binding and a finite boolean; there is no public script/selector API.
(()=>{
 const binding=__BINDING__,selector='textarea[data-hatch-composer-prehydration-input],[contenteditable="true"]',key='__musebenchContinuationPersonal',e=document.querySelector(selector);
 if(binding.arm&&e){
  let s=globalThis[key];
  if(!s||s.viewId!==binding.viewId||s.epoch!==binding.epoch){
   if(s)document.removeEventListener('input',s.listener,true);
   s={viewId:binding.viewId,epoch:binding.epoch,update:null};globalThis[key]=s;
   s.listener=event=>{if(!event.isTrusted||event.target!==e||document.activeElement!==e||!document.hasFocus())return;const began=performance.now(),text=e.value??e.textContent;
    requestAnimationFrame(()=>requestAnimationFrame(()=>{if(globalThis[key]!==s||!e.isConnected||document.activeElement!==e||!document.hasFocus()||(e.value??e.textContent)!==text||text!=='Continuation local personal')return;
     s.update={id:'personal-2',viewId:s.viewId,epoch:s.epoch,text,trusted:true,focused:true,committed:true,latencyMs:performance.now()-began};}));};
   document.addEventListener('input',s.listener,true);e.focus();
  }
 }
 return {viewId:binding.viewId,epoch:binding.epoch,sourceHash:document.querySelector('meta[name="musebench-fixture-source-sha256"]')?.content??null,text:e?.value??e?.textContent??'',focused:!!e&&document.activeElement===e&&document.hasFocus(),editable:!!e&&!e.disabled&&!e.readOnly,visible:!!e&&!!e.getClientRects().length,update:globalThis[key]?.update??null};
})()
