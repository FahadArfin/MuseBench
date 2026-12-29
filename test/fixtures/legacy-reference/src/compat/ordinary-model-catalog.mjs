import {normalizeModels} from '../shared/models.mjs';
import {assertDefaultCliWorkspace} from './ordinary-exec-session.mjs';

const unavailable=()=>Object.assign(Error('Sessionless model discovery is unavailable for this profile.'),{code:'unavailable'});

export async function readOrdinaryModelCatalog(binding,facades,scope,nativeRead){
 const revalidate=async()=>{
  await assertDefaultCliWorkspace(binding,scope.root);
  if(scope.sessionId){
   if(![...facades].some(facade=>facade.ownsNativeSession(scope)))throw unavailable();
  }else{
   for(const facade of facades)facade.assertUnowned(true);
  }
 };
 await revalidate();
 const result=await nativeRead(scope);
 await revalidate();
 const fields=[...Object.keys(scope),'catalog'].sort().join(',');
 if(!result||typeof result!=='object'||Object.keys(result).sort().join(',')!==fields||
    Object.keys(scope).some(key=>result[key]!==scope[key]))throw unavailable();
 return normalizeModels(result.catalog);
}
