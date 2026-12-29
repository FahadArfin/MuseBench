import {Transform} from 'node:stream';

const failures=new Map([[10,'protocol-error'],[11,'capacity'],[12,'remote-error'],[13,'version-mismatch'],[14,'fingerprint-mismatch'],[15,'early-eof'],[16,'cancelled'],[17,'io-failure']]);
const initialize=JSON.stringify({jsonrpc:'2.0',id:1,method:'initialize',params:{clientInfo:{name:'musebench_offline_probe',version:'1.0.0'},capabilities:{experimentalApi:true,userInputDialogs:false}}})+'\n';
const notification=JSON.stringify({jsonrpc:'2.0',method:'initialized'})+'\n';
const listModels=JSON.stringify({jsonrpc:'2.0',id:2,method:'model/list',params:{}})+'\n';
const catalogSources=new Set(['providerCatalog','fakeCatalog','unresolvedCatalog','bundledCatalog','configCatalog','other']);
const validCatalog=value=>value&&Object.keys(value).sort().join(',')==='modelCount,source'&&catalogSources.has(value.source)&&Number.isSafeInteger(value.modelCount)&&value.modelCount>=0&&value.modelCount<=200;
export function rustMspStatus(value){
 if(!value||Object.keys(value).sort().join(',')!=='cliVersion,close,initialized,wire'||typeof value.initialized!=='boolean')return null;
 if(value.cliVersion!=='matched')return ['unavailable','mismatch'].includes(value.cliVersion)&&value.wire==='not-run'&&value.initialized===false&&value.close==='not-run'?'incomplete':null;
 if(value.wire==='matched')return value.initialized&&['clean','unclean'].includes(value.close)?(value.close==='clean'?'complete':'incomplete'):null;
 if(![...failures.values(),'timed-out'].includes(value.wire)||value.close!=='unconfirmed')return null;
 if(value.initialized&&['remote-error','version-mismatch','fingerprint-mismatch'].includes(value.wire))return null;
 return 'incomplete';
}
export function rustModelsStatus(value){
 if(!value||!Object.hasOwn(value,'catalog'))return null;
 const {catalog,...base}=value;
 if(catalog!==null&&!validCatalog(catalog))return null;
 if((catalog!==null&&!base.initialized)||(base.wire==='matched'&&catalog===null))return null;
 if(base.initialized&&base.wire==='remote-error'&&catalog===null){
  return rustMspStatus({...base,initialized:false});
 }
 return rustMspStatus(base);
}

// Both child factories and the supplied version observation belong to the
// caller. The guest provides only its manifest-bound binaries and empty profile.
export async function exchangeRustMsp({spawnServer,spawnClient,signal,initializeMs=10000,closeMs=5000,readModels=false}){
 const children=[],closed=[];
 let failure,initialized=false,lines=0,outgoing='',outBytes=0,inBytes=0,stderrBytes=0,timer;
 let sideband='',catalog=null;
 let interrupt;
 const stopped=new Promise(resolve=>{interrupt=resolve;});
 function stop(reason){
  if(failure)return;
  failure=reason;
  for(const child of children){child.stdin?.destroy();child.kill();}
  interrupt();
 }
 const abort=()=>stop('cancelled');
 const arm=ms=>{clearTimeout(timer);timer=setTimeout(()=>stop('timed-out'),ms);};
 function own(spawn){
  const child=spawn();children.push(child);
  closed.push(new Promise(resolve=>{
   child.once('error',()=>stop('io-failure'));
   child.once('close',(code,signal)=>resolve({code,signal}));
  }));
  child.stdout.on('error',()=>stop('io-failure'));
  child.stderr.on('error',()=>stop('io-failure'));
  // EPIPE can precede the client's precise nonzero protocol outcome.
  child.stdin.on('error',e=>{if(e.code!=='EPIPE'&&e.code!=='ERR_STREAM_DESTROYED')stop('io-failure');});
  return child;
 }
 const result=(wire,close)=>({cliVersion:'matched',wire,initialized,close,...(readModels?{catalog}:{})});
 try{
  if(signal?.aborted)return result('cancelled','unconfirmed');
  signal?.addEventListener('abort',abort,{once:true});
  const server=own(spawnServer),client=own(spawnClient);
  arm(initializeMs);
  server.stderr.on('data',chunk=>{stderrBytes+=chunk.length;if(stderrBytes>1024*1024)stop('capacity');});
  client.stderr.on('data',chunk=>{
   if(!readModels||lines!==3||catalog||chunk.some(b=>b>=128)||sideband.length+chunk.length>128){stop('protocol-error');return;}
   sideband+=chunk.toString('ascii');
   if(!sideband.includes('\n'))return;
   let record;
   try{record=JSON.parse(sideband);}catch{stop('protocol-error');return;}
   if(!validCatalog(record)||sideband!==JSON.stringify(record)+'\n'){stop('protocol-error');return;}
   catalog=record;sideband='';arm(closeMs);server.stdin.end();
  });
  const bounded=new Transform({transform(chunk,_encoding,done){
   inBytes+=chunk.length;
   if(inBytes>2*10_485_760){stop('capacity');done();}else done(null,chunk);
  }});
  server.stdout.pipe(bounded).pipe(client.stdin);
  client.stdout.on('data',chunk=>{
   if(failure)return;
   outBytes+=chunk.length;
   if(outBytes>4096){stop('capacity');return;}
   // The native adapter emits only the fixed guest frames.
   if(chunk.some(b=>b>=128)){stop('protocol-error');return;}
   outgoing+=chunk.toString('ascii');
   let at;
   while((at=outgoing.indexOf('\n'))>=0){
    const line=outgoing.slice(0,at+1);outgoing=outgoing.slice(at+1);
    // Exact SDK framing also excludes duplicate JSON keys interpreted
    // differently by clients, relays and servers.
    ++lines;
    if(lines===1&&line===initialize){
     server.stdin.write(line);
    }else if(lines===2&&line===notification){
     if(readModels)server.stdin.write(line,error=>{if(error)stop('io-failure');else initialized=true;});
     else {arm(closeMs);server.stdin.end(line,error=>{if(error)stop('io-failure');else initialized=true;});}
    }else if(readModels&&lines===3&&line===listModels){
     arm(initializeMs);server.stdin.write(line);
    }else{stop('protocol-error');return;}
   }
  });
  // A rejected initialize must also close Muse's stdin so its owned process
  // can drain. A client can exit before its peer has written anything more.
  client.stdout.once('end',()=>{if(!server.stdin.writableEnded)server.stdin.end();});
  const exits=await Promise.race([Promise.all(closed),stopped]);
  if(failure)return result(failure,'unconfirmed');
  const [peer,adapter]=exits;
  if(outgoing||sideband||adapter.signal||adapter.code!==0||!initialized||lines!==(readModels?3:2)||(readModels&&!catalog))return result(failures.get(adapter.code)??'protocol-error','unconfirmed');
  return result('matched',peer.code===0&&peer.signal===null?'clean':'unclean');
 }catch{stop('io-failure');return result(failure,'unconfirmed');}
 finally{
  clearTimeout(timer);signal?.removeEventListener('abort',abort);
  if(failure&&children.length){
   // The outer Windows Job is the final process-tree owner and attests cleanup.
   let grace;await Promise.race([Promise.all(closed),new Promise(resolve=>{grace=setTimeout(resolve,1000);})]);clearTimeout(grace);
  }
 }
}
