// Fixed fixture-only server. The copied project's package and server scripts never run.
import http from 'node:http';
import path from 'node:path';
import {constants} from 'node:fs';
import {lstat,open,realpath} from 'node:fs/promises';

const [root,portText,challenge]=process.argv.slice(2),port=Number(portText);
if(!root||!path.isAbsolute(root)||!Number.isInteger(port)||port!==0||!/^[a-f0-9-]{36}$/.test(challenge||'')||await realpath(root)!==path.resolve(root))throw Error('Invalid tutorial preview root.');
const files=new Map([['/','index.html'],['/index.html','index.html'],['/style.css','style.css'],['/app.js','app.js']]);
const types={html:'text/html; charset=utf-8',css:'text/css; charset=utf-8',js:'text/javascript; charset=utf-8'};
const maxBytes=2n*1024n*1024n;
const sameFile=(a,b)=>(a.dev===b.dev||process.platform==='win32'&&(a.dev===0n||b.dev===0n))&&a.ino>0n&&a.ino===b.ino&&a.isFile()&&b.isFile()&&a.nlink===1n&&b.nlink===1n;
async function readOwnedFile(name){
 const target=path.join(root,name),before=await lstat(target,{bigint:true});
 if(before.isSymbolicLink()||!before.isFile()||before.nlink!==1n||before.size>maxBytes||await realpath(root)!==root||await realpath(target)!==target)throw Error('Invalid tutorial file');
 const handle=await open(target,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
 try{
  const opened=await handle.stat({bigint:true});if(!sameFile(before,opened)||opened.size>maxBytes)throw Error('Tutorial file changed');
  const buffer=Buffer.alloc(Number(opened.size)+1);let offset=0;
  while(offset<buffer.length){const {bytesRead}=await handle.read(buffer,offset,buffer.length-offset,offset);if(!bytesRead)break;offset+=bytesRead;}
  const after=await handle.stat({bigint:true});if(!sameFile(opened,after)||BigInt(offset)!==opened.size||after.size!==opened.size||after.mtimeNs!==opened.mtimeNs)throw Error('Tutorial file changed');
  return buffer.subarray(0,offset);
 }finally{await handle.close();}
}
const server=http.createServer(async(req,res)=>{
 if(!['GET','HEAD'].includes(req.method)){res.writeHead(405,{allow:'GET, HEAD'});res.end();return;}
 let pathname;try{pathname=new URL(req.url,'http://localhost').pathname;decodeURI(pathname);}catch{res.writeHead(400);res.end();return;}
 const name=files.get(pathname);if(!name){res.writeHead(404);res.end();return;}
 try{
  const data=await readOwnedFile(name);
  res.writeHead(200,{'content-type':types[name.split('.').at(-1)],'content-length':data.length,'cache-control':'no-store','x-musebench-preview-run':challenge,'content-security-policy':"default-src 'self'; style-src 'self'; script-src 'self'; img-src 'self' data:; object-src 'none'"});
  res.end(req.method==='HEAD'?undefined:data);
 }catch{res.writeHead(500);res.end('Could not read storefront file');}
});
server.listen(port,'127.0.0.1',()=>{const address=server.address();if(!address||typeof address==='string'||!address.port)throw Error('Invalid preview listener.');process.stdout.write(`MUSE_PREVIEW_READY ${challenge} ${address.port}\n`);});
