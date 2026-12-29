// Actual owned output inspection. Processes inherit the measured target Job.
import {readFile} from 'node:fs/promises';
import {runMediaProcess} from '../../electron/work-media-worker.mjs';
import {compileWorkRenderPlan} from '../shared/work-render-plan.mjs';
import {continuationHash as hash,CONTINUATION_ENCODER} from './continuation-workload-fixture.mjs';
const must=(v,m)=>{if(!v)throw Error(m);};
export const CONTINUATION_VIDEO_SETTINGS=CONTINUATION_ENCODER.settings;
export function canonicalMediaSource(document){
 const ids=new Map(document.assets.map(a=>[a.id,`sha256-${a.hash}`]));
 function visit(v){if(typeof v==='string')return ids.get(v)??v;if(Array.isArray(v))return v.map(visit);if(v&&typeof v==='object')return Object.fromEntries(Object.entries(v).filter(([k])=>!['createdAt','updatedAt'].includes(k)).map(([k,v])=>[k,visit(v)]));return v;}
 const value=visit(document);value.assets.sort((a,b)=>a.id.localeCompare(b.id));return value;
}
export function canonicalMediaPlan(document){const plan=compileWorkRenderPlan(document,CONTINUATION_VIDEO_SETTINGS),ids=new Map(document.assets.map(a=>[a.id,`sha256-${a.hash}`]));function visit(v){if(typeof v==='string')return ids.get(v)??v;if(Array.isArray(v))return v.map(visit);if(v&&typeof v==='object')return Object.fromEntries(Object.entries(v).map(([k,v])=>[ids.get(k)??k,visit(v)]));return v;}return visit(plan);}
export async function observeContinuationEncoding({studio,integration,runtime,jobId,source,inputDuringJob}){
 must(runtime?.ffmpegPath&&runtime?.ffprobePath,'sealed encoder missing');
 const job=await studio.jobs.get(jobId);must(job?.state==='completed','source export has not completed');const outcome=integration.inspect(jobId);must(outcome?.receipt?.outcome==='confirmed'&&outcome?.process?.cleanupConfirmed===true,'encoder cleanup not confirmed');
 const file=await studio.jobs.outputPath(jobId),bytes=await readFile(file);must(hash(bytes)===job.receipt.hash,'managed export bytes changed');
 const probe=JSON.parse((await runMediaProcess(runtime.ffprobePath,['-v','error','-show_format','-show_streams','-count_frames','-of','json',file],{timeoutMs:10000})).stdout),video=probe.streams.find(s=>s.codec_type==='video'),audio=probe.streams.find(s=>s.codec_type==='audio');
 must(video?.width===1280&&video?.height===720&&video.avg_frame_rate==='24/1'&&video.codec_name==='h264'&&Number(video.nb_read_frames)===720&&audio?.codec_name==='aac'&&Math.abs(Number(probe.format.duration)-30)<.12,'encoded streams do not match the fixed source workload');
 const frameHashes=[];for(const at of ['0','15','29.958333333333332']){const result=await runMediaProcess(runtime.ffmpegPath,['-v','error','-nostdin','-ss',at,'-i',file,'-frames:v','1','-pix_fmt','rgb24','-f','rawvideo','pipe:1'],{binary:true,maxOutputBytes:4*1024*1024,timeoutMs:10000});must(result.stdout.length===1280*720*3,'complete seek/decode frame missing');frameHashes.push(hash(result.stdout));}
 const sound=(await runMediaProcess(runtime.ffmpegPath,['-v','error','-nostdin','-i',file,'-map','0:a:0','-ac','1','-ar','48000','-f','f32le','pipe:1'],{binary:true,maxOutputBytes:8*1024*1024,timeoutMs:10000})).stdout;must(sound.length>=29*48000*4&&sound.length%4===0,'decoded audio incomplete');let power=0,crossings=0,previous=0;for(let i=0;i<sound.length;i+=4){const v=sound.readFloatLE(i);must(Number.isFinite(v),'invalid decoded audio');power+=v*v;if(i&&previous<=0&&v>0)crossings++;previous=v;}const rms=Math.sqrt(power/(sound.length/4)),frequency=crossings/(sound.length/4/48000);must(rms>.04&&rms<.2&&Math.abs(frequency-880)<20,'decoded source audio semantics differ');
 const jobs=await studio.jobs.list({});return{completedExports:1,width:video.width,height:video.height,fps:24,decoded:true,seekVerified:true,audioVerified:true,durationSeconds:30,jobsRemaining:jobs.filter(j=>['queued','running','cancelling'].includes(j.state)).length,planSha256:hash(canonicalMediaPlan(source)),sourceSha256:hash(canonicalMediaSource(source)),frameHashes,audioSha256:hash(sound),inputDuringJob:inputDuringJob===true,timingObservation:inputDuringJob===true?'observed-while-running':'unverified-input-window'};
}
