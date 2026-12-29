// Explicit retained /v1 client adapter. Membership, roles and optimistic
// revisions are enforced by the existing client/hub, not reimplemented here.
const fields={create:['name','description','displayName'],join:['invitation','displayName'],select:['id'],refresh:[],clearError:[],clearInvitation:[],openPage:['pageId'],savePage:['pageId','expectedRevision','title','body'],comment:['pageId','text'],resolveComment:['pageId','commentId','resolved'],restorePage:['pageId','revision','expectedRevision'],invite:['role'],revokeInvite:['inviteId'],removeMember:['memberId'],publishWork:['workId','pageId','expectedRevision'],copyToWork:['pageId','team']};
const local=new Set(['clearError','clearInvitation']);
const pick=(value,keys)=>Object.fromEntries(keys.filter(key=>Object.hasOwn(value??{},key)).map(key=>[key,structuredClone(value[key])]));
function validate(command){
  if(!command||typeof command!=='object'||Array.isArray(command)||Object.getPrototypeOf(command)!==Object.prototype||!Object.hasOwn(fields,command.type)||Object.keys(command).some(key=>key!=='type'&&!fields[command.type].includes(key)))throw Error('Unsupported Spaces command.');
  if(Buffer.byteLength(JSON.stringify(command))>800*1024)throw Error('Spaces command exceeds its supported limit.');
  for(const key of ['revision','expectedRevision'])if(Object.hasOwn(command,key)&&(!Number.isSafeInteger(command[key])||command[key]<1))throw Error('Invalid page revision.');
  if(['savePage','publishWork'].includes(command.type)&&Boolean(command.pageId)!==Object.hasOwn(command,'expectedRevision'))throw Error('Existing pages require an expected revision.');
  return structuredClone(command);
}
function project(state){
  return {...pick(state,['activeId','snapshot','page','comments','history','error','conflict','busy','lastSynced','hosting']),
    spaces:(state.spaces??[]).map(value=>pick(value,['id','spaceId','name','url','local'])),
    // An invitation is a bearer credential. Native UI can offer Copy using a
    // host-private clipboard callback, but never receives the invitation text.
    invitation:null};
}
export function createSpacesAdapter({service,allowExternal=false,copyInvitation}={}){
  if(!service||typeof service.getState!=='function'||typeof service.dispatch!=='function'||typeof service.close!=='function')throw Error('Retained Spaces service unavailable.');
  let closed=false,closing;const subscriptions=new Set();
  const live=()=>{if(closed)throw Error('Spaces adapter is closed.');};
  const readState=()=>{live();return project(service.getState());};
  return Object.freeze({
    readState,
    capabilities(){live();return{external:allowExternal===true,copyInvitation:typeof copyInvitation==='function'&&Boolean(service.getState().invitation)};},
    async command(command){live();const value=validate(command);if(!local.has(value.type)&&allowExternal!==true)throw Error('Spaces external capability is unavailable.');return project(await service.dispatch(value));},
    async getArtifact(pageId){live();return service.getArtifact(pageId);},
    // The injected callback must be scoped to the actual native clipboard
    // context. Its return value never crosses into a Rust/public response.
    async copyInvitation(){live();if(typeof copyInvitation!=='function')throw Error('Native clipboard is unavailable.');const invitation=service.getState().invitation;if(!invitation)throw Error('Create an invitation first.');try{await copyInvitation(invitation.text);}catch{throw Object.assign(Error('Clipboard outcome is unknown. Check the clipboard before copying again.'),{outcome:'unknown'});}return{copied:true};},
    subscribe(listener){live();if(typeof listener!=='function')throw Error('Invalid Spaces observer.');const unsubscribe=service.subscribe(state=>{if(!closed)listener(project(state));});subscriptions.add(unsubscribe);return()=>{subscriptions.delete(unsubscribe);unsubscribe();};},
    close(){if(!closing){closed=true;for(const unsubscribe of subscriptions)unsubscribe();subscriptions.clear();closing=Promise.resolve().then(()=>service.close()).then(()=>({closed:true}));}return closing;},
  });
}
