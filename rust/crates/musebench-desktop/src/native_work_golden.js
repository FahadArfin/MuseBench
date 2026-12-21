// Literal private native fixture callback. No arbitrary selector/script/value
// endpoint, source-session shortcut, trusted input claim, or page capability.
(()=>{
 const binding=__MUSEBENCH_GOLDEN_BINDING__;
 const ids={design:'909d0943-9339-4694-8332-f2f69f82aaaa',image:'978ea38c-c369-4a39-8055-3cb86731e1b3',slides:'eec9b965-320f-4625-8e5a-aed02d5e54e9',document:'8376e721-6f65-4a61-8079-533bad8cf79e',video:'eb3ac3e9-9531-49f6-8c9f-44e1eef5f620',motion:'5a64b920-c7fa-4903-837f-e8fa64e7d210'};
 const labels={design:'Design',image:'Image',slides:'Presentation',document:'Document',video:'Video',motion:'Motion'};
 const operations=['edit','undo','redo','save','sub-debounce-edit','observe'];
 const rejected=reason=>({status:'rejected',reason,physicalInput:false,inputMethod:'native-owned-synthetic-callbacks'});
 const targetMatches=binding.case==='native-create'?(Object.hasOwn(ids,binding.kind)&&binding.operation==='observe'&&/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(binding.itemId)):ids[binding.kind]===binding.itemId;
 if(location.href!=='https://musebench-editor.localhost/index.html'||!targetMatches||!operations.includes(binding.operation)||!/^[A-Za-z0-9_-]{1,128}$/.test(binding.actionId)||!Number.isSafeInteger(binding.epoch)||binding.epoch<1)return rejected('Finite golden scope rejected.');
 const shell=document.querySelector('main.editor-shell');
 if(!shell||shell.dataset.editorViewId!==binding.viewId||Number(shell.dataset.editorNavigationEpoch)!==binding.epoch)return rejected('Native golden view/epoch is not current.');
 const stateKey='__musebenchPrivateGolden',key=[binding.sessionId,binding.viewId,binding.epoch,binding.actionId].join(':');
 let state=globalThis[stateKey];
 if(state?.key!==key){if(state?.mutationInvoked&&!state.complete)return rejected('Earlier synthetic mutation has not settled; never replay.');state={key,stage:0,mutationInvoked:false,complete:false,beforeSequence:Number(shell.dataset.editorEditSequence),beforeRevision:Number(shell.dataset.editorRevision)};globalThis[stateKey]=state;}
 const busy=()=>!!document.querySelector('section[aria-busy="true"]')||shell.dataset.editorRetentionState==='pending';
 const unknown=()=>shell.dataset.editorRetentionState==='unknown';
 const info=()=>({status:state.complete?'callback-observed':'pending',actionId:binding.actionId,viewId:binding.viewId,epoch:binding.epoch,revision:Number(shell.dataset.editorRevision),editSequence:Number(shell.dataset.editorEditSequence),retentionState:shell.dataset.editorRetentionState,mutationInvoked:state.mutationInvoked,physicalInput:false,inputMethod:'native-owned-synthetic-callbacks',documentFocused:document.hasFocus(),visible:!!shell.getClientRects().length});
 const exactButton=(root,text)=>[...root.querySelectorAll('button')].find(button=>button.textContent?.trim()===text);
 const setValue=(element,value)=>{
  if(!element||element.disabled||element.readOnly)throw Error('Required source control is unavailable.');
  const proto=element instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;
  const setter=Object.getOwnPropertyDescriptor(proto,'value')?.set;if(!setter)throw Error('Native DOM value setter is unavailable.');
  element.focus();setter.call(element,String(value));element.dispatchEvent(new Event('input',{bubbles:true}));
 };
 const invokeMutation=action=>{if(state.mutationInvoked)return;state.mutationInvoked=true;action();};
 if(unknown())return rejected('Host retention outcome unknown; no automatic replay.');
 if(busy())return info();
 if(binding.operation==='observe'){state.complete=true;return info();}
 try{
  if(['undo','redo','save'].includes(binding.operation)){
   const label={undo:'Undo',redo:'Redo',save:'Save'}[binding.operation],button=exactButton(shell,label);
   if(!state.mutationInvoked){if(!button||button.disabled)return rejected('Required real source action is unavailable.');invokeMutation(()=>button.click());return info();}
   state.complete=binding.operation==='save'?/^Saved · revision [0-9]+$/.test(shell.querySelector('output[aria-live="polite"]')?.textContent??''):Number(shell.dataset.editorEditSequence)===state.beforeSequence+1;
   return info();
  }
  if(binding.operation==='sub-debounce-edit'){
   const title=shell.querySelector(`input[aria-label="${labels[binding.kind]} title"]`);
   if(!state.mutationInvoked){if(!title||title.value.endsWith(' • sub-debounce close'))return rejected('Unexpected sub-debounce source title.');invokeMutation(()=>setValue(title,title.value+' • sub-debounce close'));return info();}
  }else if(binding.kind==='design'||binding.kind==='image'){
   if(state.stage===0){const id=binding.kind==='design'?'editable-text':'editable-image',select=shell.querySelector(`[data-layer-id="${id}"] button[data-virtual-primary]`);if(!select)return rejected('Frozen source layer is not visible.');select.click();state.stage=1;return info();}
   if(!state.mutationInvoked){const control=shell.querySelector(`[aria-label="${binding.kind==='design'?'Layer text':'Layer rotation'}"]`);if(!control)return info();invokeMutation(()=>setValue(control,binding.kind==='design'?'Golden source café • edited':15));return info();}
  }else if(binding.kind==='slides'){
   if(!state.mutationInvoked){invokeMutation(()=>setValue(shell.querySelector('textarea[aria-label="Speaker notes"]'),'Golden speaker notes • edited'));return info();}
  }else if(binding.kind==='document'){
   if(!state.mutationInvoked){const control=shell.querySelector('[data-document-block="paragraph"] [contenteditable="true"]');if(!control)return rejected('Frozen paragraph input is unavailable.');const walker=document.createTreeWalker(control,NodeFilter.SHOW_TEXT),text=walker.nextNode();if(!text||text.textContent!=='Golden source café')return rejected('Frozen paragraph run differs from source.');invokeMutation(()=>{control.focus();text.textContent+=' • edited';control.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText',data:' • edited'}));});return info();}
  }else if(binding.kind==='video'){
   if(state.stage===0){const clip=shell.querySelector('[data-clip-id="sound"]');if(!clip)return rejected('Frozen audio clip is not visible.');clip.click();state.stage=1;return info();}
   if(!state.mutationInvoked){const control=shell.querySelector('input[aria-label="Track gain (%)"]');if(!control)return info();invokeMutation(()=>{setValue(control,50);control.blur();});return info();}
  }else if(binding.kind==='motion'){
   if(state.stage===0){const node=shell.querySelector('[data-work-canvas] [role="button"][aria-label="shape layer moving"]');if(!node)return rejected('Frozen motion node is not visible.');node.focus();node.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));state.stage=1;return info();}
   if(state.stage===1){const last=shell.querySelector('button[aria-label="x keyframe at 1 seconds"]');if(!last)return info();last.click();state.stage=2;return info();}
   const properties=shell.querySelector('aside[aria-label="Animation properties"]'),label=properties&&[...properties.querySelectorAll('label')].find(label=>label.firstChild?.textContent?.trim()==='Value'),control=label?.querySelector('input');
   if(!control)return info();
   if(state.stage===2){setValue(control,125);state.stage=3;return info();}
   if(!state.mutationInvoked){if(Number(control.value)!==125)return info();const button=exactButton(properties,'Add / update keyframe');if(!button||button.disabled)return rejected('Actual keyframe action unavailable.');invokeMutation(()=>button.click());return info();}
  }
  state.complete=state.mutationInvoked&&Number(shell.dataset.editorEditSequence)===state.beforeSequence+1&&!busy()&&!unknown();
  return info();
 }catch(error){return rejected(error.message);}
})()
