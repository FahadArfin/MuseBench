// Private ordinary source/parent channel. The Personal browser supplies the
// account from its verified provider documents and the row from its own catalog.
import {encodeFrame} from '../shared/native-host-protocol.mjs';

export function createOrdinaryPersonalPins({generation,namespace,send,budget}) {
 const pending=new Map(), reviews=new WeakMap();
 let serial=0,closed=false;
 function close() {
  closed=true;
  for(const request of pending.values()){clearTimeout(request.timer);budget.release(request.size);request.reject(Error('Personal pin owner closed.'));}
  pending.clear();
 }
 function exchange(params) {
  if(closed||pending.size>=8||serial>=100000)return Promise.reject(Error('Personal pin owner unavailable.'));
  const requestId=`personal-pins-${namespace}-${++serial}`;
  const frame={protocol:1,kind:'ordinary-personal-pins',generation,requestId,params};
  const size=encodeFrame(frame).length;
  if(!budget.tryAcquire(size))return Promise.reject(Error('Personal pin owner busy.'));
  return new Promise((resolve,reject)=>{
   const timer=setTimeout(close,5000);timer.unref?.();
   pending.set(requestId,{resolve,reject,size,timer});
   try{if(send(frame)===false)throw Error('Personal pin owner lost.');}catch{close();}
  });
 }
 return {
  async read(owner) {
   const result=await exchange({operation:'read',owner});
   if(typeof result?.basis!=='string'||!Array.isArray(result.rows)||result.rows.length>100)throw Error('Personal pins unavailable.');
   reviews.set(result.rows,{owner,basis:result.basis});return result.rows;
  },
  async write(owner,_next,{review,row,pinned,actionId}) {
   const basis=reviews.get(review);reviews.delete(review);
   if(!basis||basis.owner!==owner)throw Error('Personal pin review expired.');
   const units=s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
   const result=await exchange({operation:'set',owner,basis:basis.basis,id:row.id,pinned,actionId,row:{titleUtf16:units(row.title),labelUtf16:units(row.label),path:row.path}});
   if(result?.applied!==true)throw Error('Personal pin publication unconfirmed.');
  },
  accept(frame) {
   const req=pending.get(frame?.requestId);
   if(!req||frame.protocol!==1||frame.generation!==generation||frame.kind!=='ordinary-personal-pins-result'||
      Object.keys(frame).sort().join(',')!=='generation,kind,protocol,requestId,result')return false;
   pending.delete(frame.requestId);clearTimeout(req.timer);budget.release(req.size);
   if(frame.result===null)req.reject(Object.assign(Error('Personal pin request unavailable.'),{code:'stale'}));else req.resolve(frame.result);
   return true;
  },close
 };
}
