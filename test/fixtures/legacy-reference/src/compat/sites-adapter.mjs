// Trusted host only. The retained service owns storage, authorization, pending
// receipts and provider calls. No object from here is installed on a remote page.
import {validateBundle} from '../sites/files.mjs';
import {createSitePreviewHandler} from '../../electron/sites-protocol.mjs';

const fields={create:['title','description','template'],select:['id'],saveFile:['path','text'],saveVersion:['label'],publish:['versionId'],restore:['versionId'],unpublish:[],refresh:[],resetPublication:['confirmed'],update:['title','description','slug'],disconnect:[],chooseTeam:['teamId'],fromWork:['id'],generate:['text'],stop:[],clearError:[]};
const external=new Set(['publish','restore','unpublish','refresh','generate']);
const pick=(value,keys)=>Object.fromEntries(keys.filter(key=>Object.hasOwn(value??{},key)).map(key=>[key,structuredClone(value[key])]));
const item=value=>value?pick(value,['id','title','description','slug','createdAt','updatedAt','source','draftHash','liveVersionId','url','remoteId','remoteName','status']):null;
const shape=value=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.getPrototypeOf(value)===Object.prototype;
function validate(command){
  if(!shape(command)||!Object.hasOwn(fields,command.type)||Object.keys(command).some(key=>key!=='type'&&!fields[command.type].includes(key)))throw Error('Unsupported Sites command.');
  // Source validators remain authoritative for required values and field limits.
  if(Buffer.byteLength(JSON.stringify(command))>8*1024*1024)throw Error('Sites command exceeds its supported limit.');
  return structuredClone(command);
}
function project(state){
  return {...pick(state,['activeId','previewUrl','busy','operation','error','notice','recovery']),items:(state.items??[]).map(item),site:item(state.site),
    files:(state.files??[]).map(value=>pick(value,['path','bytes','sha1','mime'])),
    versions:(state.versions??[]).map(value=>pick(value,['id','number','label','createdAt','hash','fileCount','bytes','deployId','status','error'])),
    hosting:{...pick(state.hosting,['connected','accountName','teamId','oauthAvailable','authPending']),teams:(state.hosting?.teams??[]).map(value=>pick(value,['id','slug','name']))},
    // Full generator task/runtime objects stay in the retained view; they can
    // contain provider/session state. Native code receives availability only.
    generation:state.generation?{busy:state.generation.busy===true,task:null,runtime:null,error:null}:null};
}

export function createSitesAdapter({service,allowExternal=false}={}){
  if(!service||typeof service.getState!=='function'||typeof service.dispatch!=='function'||typeof service.close!=='function')throw Error('Retained Sites service unavailable.');
  let closed=false,closing;const subscriptions=new Set();
  const live=()=>{if(closed)throw Error('Sites adapter is closed.');};
  const permitted=()=>{if(allowExternal!==true)throw Error('Sites external capability is unavailable.');};
  const readState=()=>{live();return project(service.getState());};
  const getBundle=async(id,hash)=>{
    live();if(!/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(id??'')||!/^[a-f0-9]{64}$/.test(hash??''))return null;
    const value=await service.getBundle(id,hash);if(!value)return null;const bundle=validateBundle(value);if(bundle.hash!==hash)throw Error('Saved site content does not match its immutable version.');return bundle;
  };
  return Object.freeze({
    readState,
    capabilities:()=>({external:allowExternal===true,generation:allowExternal===true&&Boolean(service.getState().generation)}),
    async command(command){live();const value=validate(command);if(external.has(value.type))permitted();return project(await service.dispatch(value));},
    async readFile(file){live();if(typeof file!=='string'||file.length>512)throw Error('Invalid site file.');return service.readFile(file);},
    // Private bounded upload commit. The endpoint already verifies the exact
    // selected source context and base hash; source dispatch owns the write.
    async saveText(file,text){live();if(typeof file!=='string'||file.length>512||typeof text!=='string'||Buffer.byteLength(text,'utf8')>5*1024*1024)throw Error('Invalid site text.');return project(await service.dispatch({type:'saveFile',path:file,text}));},
    getBundle,createPreviewHandler:()=>createSitePreviewHandler({getBundle}),
    // Credential input and native file-picker paths are private host hooks,
    // never public semantic/browser DTOs. Preserve source consent/preflight.
    async connect(value){live();permitted();if(!shape(value)||Object.keys(value).some(key=>!['token','oauth'].includes(key))||(value.oauth===true?Object.hasOwn(value,'token'):typeof value.token!=='string')||(Object.hasOwn(value,'oauth')&&typeof value.oauth!=='boolean'))throw Error('Unsupported Sites connection.');return project(await service.connect(structuredClone(value)));},
    async pollAuth(){live();permitted();return project(await service.pollAuth());},
    async importFolder(folder,{replaceId=null}={}){live();return project(await service.importFolder(folder,{replaceId}));},
    subscribe(listener){live();if(typeof listener!=='function')throw Error('Invalid Sites observer.');const unsubscribe=service.subscribe(state=>{if(!closed)listener(project(state));});subscriptions.add(unsubscribe);return()=>{subscriptions.delete(unsubscribe);unsubscribe();};},
    close(){if(!closing){closed=true;for(const unsubscribe of subscriptions)unsubscribe();subscriptions.clear();closing=Promise.resolve().then(()=>service.close()).then(()=>({closed:true}));}return closing;},
  });
}
