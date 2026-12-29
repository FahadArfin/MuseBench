import {createServer} from 'node:http';
import {randomBytes,timingSafeEqual} from 'node:crypto';
import {Readable} from 'node:stream';
import {pipeline} from 'node:stream/promises';
import {EDITOR_DOCUMENT_URL,EDITOR_CSP} from '../shared/native-editor-protocol.mjs';

const NATIVE_HEADER='x-musebench-editor-view';
const EDITOR_ORIGIN=new URL(EDITOR_DOCUMENT_URL).origin;
/** One host-owned listener per trusted view. This module never accepts a path,
 * destination URL, proxy target or page-provided source. nativeHeaderGrant is a
 * host-only value for WebResourceRequested injection; never send it to the page. */
export async function createWorkAssetServer({editor,source}) {
  if(!editor||source?.url!==EDITOR_DOCUMENT_URL||source?.topFrame!==true)throw Error('Trusted editor source required');
  const boundSource=Object.freeze({...source}),secret=randomBytes(32).toString('base64url'),secretBytes=Buffer.from(secret);
  const sockets=new Set(),handlers=new Set();let origin,authority,active=0,closed=false,closePromise,offRevoke;
  const server=createServer({maxHeaderSize:8192,requestTimeout:15_000,headersTimeout:5_000,keepAliveTimeout:1_000},(req,res)=>{
    const task=handle(req,res).catch(()=>res.destroy()).finally(()=>handlers.delete(task));handlers.add(task);
  });
  async function handle(req,res){
    const deny=status=>{res.writeHead(status,{'cache-control':'no-store','connection':'close','content-length':'0'});res.end();};
    if(closed)return deny(403);
    if(!['GET','HEAD','OPTIONS'].includes(req.method))return deny(405);
    const supplied=req.headers[NATIVE_HEADER];
    if(req.headers.host!==authority||typeof supplied!=='string'||!/^[A-Za-z0-9_-]{43}$/.test(supplied)||!timingSafeEqual(Buffer.from(supplied),secretBytes)
      ||req.headers.origin!==undefined&&req.headers.origin!==EDITOR_ORIGIN)return deny(403);
    if(req.url.length>2048||!/^\/asset\/[A-Za-z0-9_-]{1,128}\/[A-Za-z0-9_-]{1,128}(?:\?|$)/.test(req.url))return deny(404);
    if(req.headers['transfer-encoding']||req.headers['content-length']&&req.headers['content-length']!=='0')return deny(400);
    if(active>=8)return deny(429);
    active++;
    let response;
    try {
      const managed='musebench-work-asset://asset'+req.url.slice('/asset'.length);
      const headers=new Headers();if(req.headers.range)headers.set('range',req.headers.range);
      response=await editor.assetRequest(boundSource,new Request(managed,{method:req.method,headers}));
      if(closed||res.destroyed){await response.body?.cancel();return;}
      const outgoing=Object.fromEntries(response.headers);
      outgoing['access-control-allow-origin']=EDITOR_ORIGIN;
      outgoing['access-control-allow-headers']='Range';
      outgoing['vary']='Origin';
      outgoing['cache-control']='no-store';
      outgoing['x-content-type-options']='nosniff';
      outgoing['cross-origin-resource-policy']='cross-origin';
      res.writeHead(response.status,outgoing);
      if(response.body)await pipeline(Readable.fromWeb(response.body,{highWaterMark:64*1024}),res);else res.end();
    }catch{
      if(!res.headersSent&&!res.destroyed)deny(404);else res.destroy();
    }finally{active--;}
  }
  server.maxConnections=8;server.maxRequestsPerSocket=128;server.maxHeadersCount=16;
  server.on('connection',socket=>{sockets.add(socket);socket.on('close',()=>sockets.delete(socket));});
  server.on('clientError',(_error,socket)=>socket.destroy());
  server.on('upgrade',(_request,socket)=>socket.destroy());
  server.on('connect',(_request,socket)=>socket.destroy());
  await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',()=>{server.removeListener('error',reject);resolve();});});
  authority=`127.0.0.1:${server.address().port}`;origin=`http://${authority}`;
  try{offRevoke=editor.subscribeViewRevocation(boundSource,()=>{void close();});}catch{await close();throw Error('Editor source was revoked during asset server startup');}
  // Listener failures revoke authority just like explicit close; never log the secret or URLs.
  server.on('error',()=>{void close();});
  function close(){
    if(closed)return closePromise??Promise.resolve();
    closed=true;offRevoke?.();editor.revokeView(boundSource.viewId);
    // A closed listener/socket does not prove an asynchronous asset resolver or
    // reader has settled. Keep ownership until both the OS listener and every
    // admitted handler complete; no deadline is promoted into clean teardown.
    closePromise=new Promise(resolve=>server.close(()=>resolve())).then(async()=>{await Promise.all([...handlers]);});
    for(const socket of sockets)socket.destroy();sockets.clear();return closePromise;
  }
  return Object.freeze({origin,
    nativeHeaderGrant(){if(closed)throw Error('Editor asset server closed');return {origin,header:NATIVE_HEADER,secret};},
    assetUrl(address){if(closed)throw Error('Editor asset server closed');const managed=new URL(editor.assetUrl(boundSource,address));return `${origin}/asset${managed.pathname}${managed.search}`;},
    // Only this exact ephemeral origin is added to the fixed policy, never a wildcard or remote host.
    contentSecurityPolicy(){return EDITOR_CSP.replace("img-src 'self'",`img-src ${origin} 'self'`).replace('media-src ',`media-src ${origin} `);},
    close,
  });
}
