import {HostError,identifier} from '../shared/native-host-protocol.mjs';

const METHODS=new Set(['register','revoke','begin','chunk','finish','cancel','beginExport','exportChunk','finishExport','workImport','workRevision','projectDirectory']);
export function validateNativeFileEnvelope(value,generation){
  if(!value||value.protocol!==2||value.generation!==generation||value.kind!=='file.native.request'||value.domain!=='file'||Object.keys(value).length!==7||Object.keys(value).some(k=>!['protocol','generation','kind','domain','requestId','method','params'].includes(k))||!METHODS.has(value.method))throw new HostError('rejected','Invalid private file envelope.');
  identifier(value.requestId,'request ID');
  if(!/^file-[1-9][0-9]*-[1-9][0-9]*$/.test(value.requestId)||!value.params||typeof value.params!=='object'||Array.isArray(value.params)||Buffer.byteLength(JSON.stringify(value))>60*1024)throw new HostError('rejected','Invalid private file request.');
}
// This endpoint is attached only to the authenticated inherited process pipe.
// It is never an editor/page/public app-control adapter. Native source owner
// identity is derived from the closed domain and numeric mailbox namespace.
export function createNativeFileEndpoint({transfer,generation,financeRevision,work,code}){
  const owners=new Map();let closed=false;
  const reject=message=>{throw new HostError('denied',message);};
  return{
    async request(request){
      validateNativeFileEnvelope(request,generation);if(closed)reject('Native file endpoint closed.');
      const channel=request.requestId.split('-')[1],p=request.params;
      if(request.method==='projectDirectory'){
        if(!code?.registerProjectDirectory)reject('Project directory owner unavailable.');
        const keys=['target','selection','path','volume','index'];
        if(Object.keys(p).length!==keys.length||keys.some(k=>!Object.hasOwn(p,k)))reject('Exact selected project binding required.');
        return {capability:await code.registerProjectDirectory(p)};
      }
      if(request.method==='workRevision'){
        if(Object.keys(p).length!==1||!Object.hasOwn(p,'itemId')||!work?.readRevision)reject('Exact Work item revision required.');
        if(typeof p.itemId!=='string'||!/^[A-Za-z0-9_.:-]{1,128}$/.test(p.itemId))reject('Finite Work item identity required.');
        return{revision:await work.readRevision(p.itemId)};
      }
      if(request.method==='register'&&p.domain==='code'){
        const keys=['domain','windowId','viewId','documentEpoch','target','selection','draftRevision','actionId'];
        if(!code||Object.keys(p).length!==keys.length||Object.keys(p).some(k=>!keys.includes(k)))reject('Native Code source binding required.');
        const previous=owners.get(channel);
        if(previous&&(previous.domain!=='code'||p.documentEpoch<previous.documentEpoch||p.actionId===previous.actionId))reject('Native Code owner identity must advance.');
        if(previous){const receipt=await code.revoke(previous.codeRegistration);if(receipt.cleanup!=='confirmed')reject('Previous Code file operation remains unknown.');previous.live=false;}
        const record={...p,live:true,purposes:new Map()};
        record.codeRegistration=code.register({generation,ownerId:`native-code-${channel}`,windowId:p.windowId,viewId:p.viewId,documentEpoch:p.documentEpoch,target:p.target,selection:p.selection,draftRevision:p.draftRevision,actionId:p.actionId},()=>record.live&&!closed);
        record.cap=code.transferAuthority(record.codeRegistration);owners.set(channel,record);return{registered:true};
      }
      if(request.method==='register'){
        const keys=['domain','sourceChannel','windowId','documentEpoch','sourceRevision','itemId'];
        if(Object.keys(p).length!==keys.length||Object.keys(p).some(k=>!keys.includes(k))||!['finance','work'].includes(p.domain)||!Number.isSafeInteger(p.sourceChannel)||p.sourceChannel<1)reject('Native source binding required.');
        const previous=owners.get(channel);
        if(previous&&(p.domain!==previous.domain||p.sourceChannel!==previous.sourceChannel||p.documentEpoch<=previous.documentEpoch))reject('Native file owner epoch must advance.');
        if(p.domain==='finance'&&(p.itemId!==null||financeRevision?.()!==p.sourceRevision))reject('Finance source revision unavailable or stale.');
        if(p.domain==='work'&&p.itemId!==null&&await work.readRevision(p.itemId)!==p.sourceRevision)reject('Work source revision stale.');
        if(previous){previous.live=false;await transfer.revoke(previous.cap);}
        const record={...p,live:true};
        const binding={generation,ownerId:p.domain==='finance'?`native-finance-${p.sourceChannel}`:'native-work-shell',windowId:p.windowId,documentEpoch:p.documentEpoch,sourceRevision:p.sourceRevision,itemId:p.itemId};
        record.cap=transfer.register(binding,()=>record.live&&!closed);
        owners.set(channel,record);return{registered:true};
      }
      const owner=owners.get(channel);if(!owner?.live)reject('Native file owner is not registered.');
      if(request.method==='revoke'){if(Object.keys(p).length)reject('Invalid revoke.');owner.live=false;return owner.domain==='code'?code.revoke(owner.codeRegistration):transfer.revoke(owner.cap);}
      if(owner.domain==='code'){
        if(!['begin','chunk','finish','cancel'].includes(request.method))reject('Native Code file method unavailable.');
        if(request.method==='begin'){if(!['codeImage','codeConversation'].includes(p.purpose))reject('Native Code file purpose required.');const result=await transfer.begin(owner.cap,p);owner.purposes.set(result.transferId,p.purpose);return result;}
        if(request.method==='finish'){const purpose=owner.purposes.get(p.transferId);if(!purpose)reject('Native Code transfer is foreign.');const result=await transfer.finish(owner.cap,p);owner.purposes.delete(p.transferId);return{...result,grant:code.bindGrant(owner.codeRegistration,result.grant,purpose)};}
        const result=await transfer[request.method](owner.cap,p);if(request.method==='cancel')owner.purposes.delete(p.transferId);return result;
      }
      if(request.method==='workImport'){
        if(owner.domain!=='work'||!work?.importFile)reject('Work import unavailable.');
        const keys=['grant','command'];if(Object.keys(p).length!==2||Object.keys(p).some(k=>!keys.includes(k))||!p.command||typeof p.command!=='object')reject('Invalid Work import.');
        const command=structuredClone(p.command),itemId=command.itemId??null;
        if(itemId!==owner.itemId||itemId!==null&&await work.readRevision(itemId)!==owner.sourceRevision)reject('Work import revision stale.');
        return transfer.runWorkImport(owner.cap,{grant:p.grant,type:command.type,itemId,revision:owner.sourceRevision},()=>work.importFile(command));
      }
      if(['beginExport','exportChunk','finishExport'].includes(request.method)&&owner.domain!=='work')reject('Work export owner required.');
      if(request.method==='begin'&&((owner.domain==='finance')!==(p.purpose==='financeCsv')))reject('Native file purpose belongs to another source domain.');
      return transfer[request.method](owner.cap,p);
    },
    async close(){
      closed=true;let error;
      try{await code?.closePlatform();}catch(cause){error=cause;}
      for(const owner of owners.values())owner.live=false;
      const result=await transfer.close();if(error)throw error;return result;
    },
  };
}
