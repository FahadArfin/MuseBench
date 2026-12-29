import {createHash} from 'node:crypto';
import {validateEditorContext} from '../shared/native-editor-context-protocol.mjs';
const fault=(code,message)=>Object.assign(Error(message),{code});
const digest=document=>createHash('sha256').update(JSON.stringify(document)).digest('hex');

/** Host-private authority over the existing sole writer and acknowledged retained
 * drafts. The renderer supplies only finite parameters; never paths or callbacks. */
export function createEditorContextAuthority({snapshot,brands,presenterFactory,resolveAsset}){
 let live=true,unknown=false,pending=false,presenter=null,presenterStarting=null,active=null,release=null,opening=false;
 const check=()=>{if(!live)throw fault('revoked','Editor context revoked.');if(unknown)throw fault('unknown','Previous editor context outcome is unknown; never replay.');};
 async function capture(params){
  check();const current=await snapshot();check();
  if(params&&(current.revision!==params.revision||current.editSequence!==params.editSequence||digest(current.document)!==params.documentSha256))throw fault('stale','Editor context snapshot is stale.');
  return {...current,documentSha256:digest(current.document)};
 }
 const stamp=value=>JSON.stringify([value.generation,value.viewId,value.navigationEpoch,value.itemId,value.revision,value.editSequence,value.documentSha256]);
 async function owner(){check();if(release)throw fault('rejected','Presenter owner is closing.');if(!presenterFactory)throw fault('unavailable','Owned presenter is unavailable.');if(!presenterStarting)presenterStarting=Promise.resolve(presenterFactory({resolveAsset})).then(value=>presenter=value);const value=await presenterStarting;check();return value;}
 async function invalidate(){active=null;if(!release){const previous=presenterStarting;release=(async()=>{if(previous){const owned=await previous;await owned.revoke();}if(presenterStarting===previous){presenterStarting=null;presenter=null;}})().catch(error=>{unknown=true;throw error;}).finally(()=>{release=null;});}return release;}
 return Object.freeze({
  async request(method,params){
   validateEditorContext(method,params);check();if(pending)throw fault('rejected','Editor context operation is pending.');pending=true;
   try{
    if(method==='editor.context.brands'){if(!brands)throw fault('unavailable','Brand authority unavailable.');const result=await brands({type:'brands',action:'list'});check();return {kits:result.kits};}
    if(method==='editor.context.prepareBrand'){
     if(!brands)throw fault('unavailable','Brand authority unavailable.');const before=await capture(params);
     const result=await brands({type:'brands',action:'prepare',itemId:before.itemId,brandId:params.brandId});
     const after=await capture(params);if(stamp(before)!==stamp(after))throw fault('stale','Editor changed during brand preparation.');
     return {...result,nonce:params.nonce};
    }
    if(method==='editor.context.presenterRevoke'){await invalidate();return {closed:true};}
    if(method==='editor.context.presenterDisplays'){const value=await owner();return {displays:await value.displays()};}
    const current=await capture(params),owned=await owner();
    if(method==='editor.context.presenterOpen'){
     if(active||release)throw fault('rejected','Close the owned presenter before replacement.');
     opening=true;const receipt=await owned.open({current,displayId:params.displayId,index:params.index});opening=false;
     if(stamp(await capture(params))!==stamp(current)){await invalidate();throw fault('stale','Editor changed during presenter open.');}
     if(typeof receipt?.nonce!=='string'||!/^[A-Za-z0-9_-]{1,128}$/.test(receipt.nonce))throw fault('unknown','Presenter owner receipt is invalid.');active={nonce:receipt.nonce,stamp:stamp(current)};return receipt;
    }
    if(!active||active.nonce!==params.nonce||active.stamp!==stamp(current)){await invalidate();throw fault('stale','Presenter owner is stale.');}
    if(method==='editor.context.presenterSlide')return await owned.slide({nonce:params.nonce,index:params.index});
    const result=await owned.close({nonce:params.nonce});active=null;return result;
   }catch(error){if(error.code==='unknown')unknown=true;throw error;}finally{pending=false;opening=false;}
  },
  // Called synchronously as draft/commit admission changes authoritative content.
  changed(){if(active||opening)void invalidate().catch(()=>{});},
  async revoke(){live=false;await invalidate();},
  state(){return {pending,unknown,active:!!active,closing:!!release};},
 });
}
