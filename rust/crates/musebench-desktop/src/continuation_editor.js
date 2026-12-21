// Private literal fixture action. Only the native owner substitutes this finite
// binding. There is no public EditorClient probe, script or selector endpoint.
(()=>{
 const binding=__BINDING__,key='__musebenchContinuationEditor';
 const labels={design:'Design',image:'Image',slides:'Presentation',document:'Document',video:'Video',motion:'Motion'},e=document.querySelector(`input[aria-label="${labels[binding.kind]} title"]`),busy=!!document.querySelector('section[aria-busy="true"]');
 let state=globalThis[key];
 if(!state||state.viewId!==binding.viewId||state.epoch!==binding.epoch){if(state)document.removeEventListener('input',state.listener,true);state={viewId:binding.viewId,epoch:binding.epoch,operation:null,update:null};globalThis[key]=state;}
 if(binding.arm&&e&&state.operation!==binding.operation){
  if(state.listener)document.removeEventListener('input',state.listener,true);state.operation=binding.operation;state.update=null;
  state.listener=event=>{
   const owner=e.closest('main.editor-shell'),revision=Number(owner?.dataset.editorRevision),sequence=Number(owner?.dataset.editorEditSequence);
   if(!event.isTrusted||event.target!==e||document.activeElement!==e||!document.hasFocus()||!owner||owner.dataset.editorViewId!==binding.viewId||Number(owner.dataset.editorNavigationEpoch)!==binding.epoch||(binding.revision!==undefined&&revision!==binding.revision))return;
   const began=performance.now(),text=e.value;if(text!==binding.expected)return;const eventOwner={revision,sequence,text},isCurrent=()=>globalThis[key]===state&&e.isConnected&&e.closest('main.editor-shell')===owner&&owner.dataset.editorViewId===binding.viewId&&Number(owner.dataset.editorNavigationEpoch)===binding.epoch&&Number(owner.dataset.editorRevision)===revision&&document.activeElement===e&&document.hasFocus();
   state.eventOwner=eventOwner;
   requestAnimationFrame(()=>requestAnimationFrame(()=>{
    if(!isCurrent()||state.eventOwner!==eventOwner)return;const frameLatencyMs=performance.now()-began;
    const acknowledge=()=>{
     if(!isCurrent()||state.eventOwner!==eventOwner||performance.now()-began>10000)return;
     const nowSequence=Number(owner.dataset.editorEditSequence),retained=owner.dataset.editorHostRetained==='true',stateValue=owner.dataset.editorRetentionState;
     if(nowSequence>sequence+1||stateValue==='unknown')return;
     if(nowSequence!==sequence+1||e.value!==text||document.querySelector('section[aria-busy="true"]')||(retained&&stateValue!=='retained')){requestAnimationFrame(acknowledge);return;}
     const retentionAcknowledgedMs=performance.now()-began;
     requestAnimationFrame(()=>requestAnimationFrame(()=>{
      if(!isCurrent()||state.eventOwner!==eventOwner||e.value!==text||Number(owner.dataset.editorEditSequence)!==sequence+1||document.querySelector('section[aria-busy="true"]'))return;
      state.update={id:binding.inputId,viewId:state.viewId,epoch:state.epoch,revision,editSequence:sequence+1,text,trusted:true,focused:true,committed:true,commitScope:retained?'acknowledged-host-retained-draft':'source-session-update',frameLatencyMs,retentionAcknowledgedMs,latencyMs:performance.now()-began};
      if(binding.operation==='encoding-edit'){e.blur();const save=[...document.querySelectorAll('button')].find(value=>value.textContent==='Save');if(save&&!save.disabled){state.saveInvoked=true;save.click();}}
     }));
    };acknowledge();
   }));
  };
  document.addEventListener('input',state.listener,true);e.focus();e.select();
 }
 if(!binding.arm&&binding.operation!=='observe'&&state.operation!==binding.operation&&e&&!busy){
  const label={undo:'Undo',redo:'Redo',save:'Save'}[binding.operation],button=label?[...document.querySelectorAll('button')].find(value=>value.textContent===label):null;
  if(button&&!button.disabled){state.operation=binding.operation;state.invoked=true;button.click();}
 }
 const status=document.querySelector('output[aria-live="polite"]')?.textContent??'',visible=!!e&&!!e.getClientRects().length;
 return {viewId:binding.viewId,epoch:binding.epoch,text:e?.value??'',focused:!!e&&document.activeElement===e&&document.hasFocus(),editable:!!e&&!e.disabled&&!e.readOnly,visible,busy,invoked:state.operation===binding.operation&&state.invoked===true,saved:/^Saved · revision [0-9]+$/.test(status),update:state.update};
})()
