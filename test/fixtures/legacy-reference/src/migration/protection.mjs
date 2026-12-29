// Disposable synthetic migration orchestration only. A fixture Finance bridge
// can supply the separately owned legacy and native protectors. No installed
// profile lookup, generic secret migration or renderer API is provided here.
import {StorageError} from './contracts.mjs';
import {claimStageProtectionAuthority} from './stage.mjs';
const IDS=new Set(['finance','browser-login','code-billing','discovery-oauth','spaces-connections','sites-hosting','mobile-pairing']);
const MAX_CIPHERTEXT=40*1024*1024,MAX_PLAINTEXT=20*1024*1024;
const fail=code=>{throw new StorageError(code);};
// Never propagate provider Error instances, causes, stacks or custom properties.
const redact=error=>new StorageError(['INVALID','PATH_UNSAFE','BUSY','STALE_OWNER','UNSUPPORTED','CORRUPT','CONFLICT','CANCELLED','UNKNOWN','IO'].includes(error?.code)?error.code:'CORRUPT');
export function createSecretMigrationAdapter({stage,providers={}}={}){
 const authority=claimStageProtectionAuthority(stage),receipts=new WeakMap();
 async function probe(storeId){
  if(!IDS.has(storeId))fail('INVALID');
  // Chromium state is only preserved opaque in the old stage; no cookie DB is
  // admitted as WebView2 state and safeStorage ciphertext is never a native key.
  if(storeId!=='finance')return Object.freeze({available:false,mode:'reauth-required'});
  const provider=Object.hasOwn(providers,storeId)?providers[storeId]:null;
  try{if(typeof provider?.legacyDecrypt==='function'&&typeof provider?.encrypt==='function'&&typeof provider?.decrypt==='function'&&await provider.available?.()===true)return Object.freeze({available:true,mode:'reprotect'});}
  catch(error){throw redact(error);}
  return Object.freeze({available:false,mode:storeId==='finance'?'unavailable':'reauth-required'});
 }
 async function available(provider){if(await provider.available?.()!==true)fail('UNSUPPORTED');}
 return Object.freeze({probe,issue:storeId=>authority.issue(storeId),
  async review(){try{return await authority.review();}catch(error){throw redact(error);}},
  async reprotect(request){
   try{return await authority.exchange(request,async context=>{
    const {storeId,sourceIdentityDigest}=context,availability=await probe(storeId);
    let ciphertext,plaintext,encrypted,roundtrip,ciphertextDigest=null,outcome='reauth-required';
    try{
     if(availability.mode==='unavailable')fail('UNSUPPORTED');
     if(availability.mode==='reprotect'){
      const provider=providers[storeId];ciphertext=await context.readCiphertext(MAX_CIPHERTEXT);
      plaintext=await provider.legacyDecrypt(ciphertext);
      if(!Buffer.isBuffer(plaintext)||!plaintext.length||plaintext.length>MAX_PLAINTEXT)fail('INVALID');
      const text=new TextDecoder('utf-8',{fatal:true}).decode(plaintext);
      if(storeId==='finance'){
       const value=JSON.parse(text);
       // Mirror the retained FinanceStore's version and serialized-write bound.
       // The store/service continues to own domain schema and native format.
       if(value?.version!==1)fail('CORRUPT');
       if(Buffer.byteLength(JSON.stringify(value),'utf8')>MAX_PLAINTEXT)fail('INVALID');
      }
      await available(provider);encrypted=await provider.encrypt(plaintext);
      if(!Buffer.isBuffer(encrypted)||!encrypted.length||encrypted.length>MAX_CIPHERTEXT)fail('INVALID');
      if(encrypted.equals(plaintext))fail('CORRUPT');
      roundtrip=await provider.decrypt(encrypted);
      if(!Buffer.isBuffer(roundtrip)||roundtrip.length>MAX_PLAINTEXT||!roundtrip.equals(plaintext))fail('CORRUPT');
      await available(provider);ciphertextDigest=await context.writeCiphertext(encrypted);outcome='reprotected';
     }
     const receipt=Object.freeze({storeId,ciphertextDigest,sourceIdentityDigest,outcome});
     receipts.set(receipt,{request,ciphertextDigest});return receipt;
    }finally{ciphertext?.fill(0);if(Buffer.isBuffer(plaintext))plaintext.fill(0);if(Buffer.isBuffer(encrypted))encrypted.fill(0);if(Buffer.isBuffer(roundtrip))roundtrip.fill(0);}
   });}catch(error){throw redact(error);}
  },
  async verify(receipt){
   const privateReceipt=receipts.get(receipt);if(!privateReceipt)return Object.freeze({verified:false});
   try{return Object.freeze({verified:await authority.verify(privateReceipt.request,privateReceipt.ciphertextDigest)});}catch{return Object.freeze({verified:false});}
  },
  async readiness(){
   const stores=await authority.stores();
   // Fixture provider success proves orchestration only; it does not qualify
   // legacy decryption, purpose-scoped OS protection or readable native Finance.
   return Object.freeze({protectedStores:stores.includes('finance')?'blocked':stores.length?'reauth-required':'verified',status:'blocked'});
  },
 });
}
