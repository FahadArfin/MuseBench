// Private, bounded diagnostics only. Uses existing source clock observations;
// no timer, file, source admission or CPU attribution of its own.
const stages=new Set(['arming','verify-owner','verify-receipts','read-ui','advance-source','observe-source','publish-source','publish-directory','publish-open','publish-write','publish-sync','publish-stat','publish-close','publish-reread','publish-complete','drain','between-ticks']);
const observers=new Set(['source','tick','watchdog','data','marker']);
const finite=value=>typeof value==='number'&&Number.isFinite(value)&&value>=0;
export function createSourceTiming(){
 let observations=0,previous=null,watchdog=null,maxObservedGapMs=0,maxWatchdogGapMs=0,firstFailure=null;
 const recent=[];
 const data=()=>({observations,droppedObservations:Math.max(0,observations-recent.length),maxObservedGapMs,maxWatchdogGapMs,recent});
 return Object.freeze({
  observe(stage,atMs,observer='source'){
   if(!stages.has(stage)||!observers.has(observer)||!finite(atMs)||previous!==null&&atMs<previous)return;
   const gapMs=previous===null?null:atMs-previous;
   maxObservedGapMs=Math.max(maxObservedGapMs,gapMs??0);
   if(observer==='watchdog'){if(watchdog!==null)maxWatchdogGapMs=Math.max(maxWatchdogGapMs,atMs-watchdog);watchdog=atMs;}
   previous=atMs;observations=Math.min(Number.MAX_SAFE_INTEGER,observations+1);
   if(recent.length===32)recent.shift();recent.push({stage,observer,atMs,gapMs});
  },
  fail(atMs,lastAdvanceMs,sourceOriginMs){
   if(firstFailure!==null)return;
   firstFailure=structuredClone({...data(),atMs:finite(atMs)?atMs:null,lastAdvanceMs:finite(lastAdvanceMs)?lastAdvanceMs:null,sourceOriginMs:finite(sourceOriginMs)?sourceOriginMs:null,sinceLastAdvanceMs:finite(atMs)&&finite(lastAdvanceMs)&&atMs>=lastAdvanceMs?atMs-lastAdvanceMs:null});
  },
  snapshot(){return structuredClone({schemaVersion:1,scope:'private-source-timing-diagnostic',clock:'source-performance-now-ms',attribution:'source-clock-observation-gaps-not-cpu-or-event-loop-causality',...data(),firstFailure,runtimeAcceptance:false});},
 });
}
