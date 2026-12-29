// Desktop device settings only. Phone commands remain behind the retained
// mobile-host TLS/token/origin/idempotency boundary; no send bypass is exposed.
const fields={status:[],start:[],stop:[],pair:['address'],revoke:['id']};
function validate(value){
  if(!value||typeof value!=='object'||Array.isArray(value)||Object.getPrototypeOf(value)!==Object.prototype||!Object.hasOwn(fields,value.type)||Object.keys(value).some(key=>key!=='type'&&!fields[value.type].includes(key)))throw Error('Unsupported mobile device command.');
  if(value.type==='pair'&&(typeof value.address!=='string'||value.address.length>100))throw Error('Choose a local desktop address.');
  if(value.type==='revoke'&&(typeof value.id!=='string'||!/^[-\w]{1,100}$/.test(value.id)))throw Error('Choose a paired device.');
  return structuredClone(value);
}
function project(state){return{running:state.running===true,port:state.port??null,name:state.name,addresses:structuredClone(state.addresses??[]),devices:(state.devices??[]).map(({id,name,createdAt})=>({id,name,createdAt})),pairing:null,...(state.simulation===true?{simulation:true}:{})};}
export function createMobileAdapter({host,allowHosting=false,copyPairing}={}){
  if(!host||typeof host.command!=='function'||typeof host.close!=='function')throw Error('Retained mobile host unavailable.');
  let closed=false,closing;
  const live=()=>{if(closed)throw Error('Mobile adapter is closed.');};
  const readStatus=async()=>{live();return project(await host.command({type:'status'}));};
  return Object.freeze({
    readStatus,
    capabilities:()=>({hosting:allowHosting===true,copyPairing:typeof copyPairing==='function'}),
    async command(command){live();const value=validate(command);if(['start','pair'].includes(value.type)&&allowHosting!==true)throw Error('Mobile hosting capability is unavailable.');return project(await host.command(value));},
    async copyPairing(){live();if(typeof copyPairing!=='function')throw Error('Native clipboard is unavailable.');const state=await host.command({type:'status'});if(!state.pairing)throw Error('Create an unexpired pairing first.');try{await copyPairing(state.pairing.link);}catch{throw Object.assign(Error('Clipboard outcome is unknown. Check the clipboard before copying again.'),{outcome:'unknown'});}return{copied:true};},
    close(){if(!closing){closed=true;closing=Promise.resolve().then(()=>host.close()).then(()=>({closed:true}));}return closing;},
  });
}
