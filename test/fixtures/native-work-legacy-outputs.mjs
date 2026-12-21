import assert from 'node:assert/strict';
import path from 'node:path';
import {mkdir,realpath,readFile,writeFile} from 'node:fs/promises';
import {spawnSync} from 'node:child_process';
import {chromium} from 'playwright';
import {createWorkService} from '../../src/work/index.mjs';
import {WORK_EXAMPLES,createWorkDraft} from '../../src/shared/work-catalog.mjs';
import {demoArtifact,renderArtifactHtml} from '../../src/shared/work-artifacts.mjs';

const [directory,mode]=process.argv.slice(2);
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(directory),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const dir=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});const unavailable=()=>{throw Error('Offline Work output');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable};
const service=await createWorkService({dataDir,projectsDir,runtime});
const fps=12, width=1280, height=720, indices=[0,6,23,24,30,47];
try{
  if(mode==='seed'){
    const items={};
    for(const t of WORK_EXAMPLES){
      const created=await service.dispatch(createWorkDraft(t,{reasoning:'high',approval:'ask'}));assert.equal(created.error,null);
      if(t.kind==='motion'){
        const a=demoArtifact('motion','finance');a.scenes=a.scenes.slice(0,2).map(s=>({...s,duration:2}));
        a.charts[0].values=[-20,40,70];a.sections=[];const saved=await service.dispatch({type:'saveArtifact',artifact:a});assert.equal(saved.error,null);
      }
      items[t.kind]=created.item.id;
    }
    process.stdout.write(JSON.stringify({itemId:items.motion,items}));
  }else if(mode==='verify'){
    const browser=await chromium.launch({headless:true,args:['--disable-background-networking','--disable-component-update']});
    try{
      const page=await browser.newPage({viewport:{width,height},deviceScaleFactor:1});await page.route('**/*',r=>r.abort());
      for(const t of WORK_EXAMPLES){
        const item=service.getState().items.find(r=>r.kind===t.kind);const selected=await service.dispatch({type:'select',id:item.id});
        const a=selected.artifact,options={theme:'dark',updatedAt:selected.artifactUpdatedAt};
        const fixed=s=>s.replaceAll(/(nonce-|nonce=")[a-f0-9]{32}/gu,'$1FIXED');
        assert.equal(fixed(await readFile(path.join(dir,t.kind+'.html'),'utf8')),fixed(renderArtifactHtml(a,options)));
        await page.setContent(renderArtifactHtml(a,options));await page.evaluate(async()=>{await document.fonts.ready;for(const d of document.querySelectorAll('details'))d.open=true;});
        await page.pdf({path:path.join(dir,'original-'+t.kind+'.pdf'),printBackground:true,preferCSSPageSize:true,format:'A4',landscape:['slides','motion'].includes(t.kind),margin:{top:'0.35in',right:'0.35in',bottom:'0.35in',left:'0.35in'}});
        if(t.kind==='motion'){
          await page.setContent(renderArtifactHtml(a,{...options,exportMode:true,width,height}));
          for(const n of indices){
            await page.evaluate(async seconds=>{window.museMotion.seek(seconds);await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));},n/fps);
            await page.screenshot({path:path.join(dir,'frame-'+n+'.png')});
          }
        }
      }
    }finally{await browser.close();}
    const mediaHome=process.env.MUSEBENCH_WORK_PRINT_PACKAGE;
    const exe=name=>path.join(mediaHome,'runtime','media',name+'.exe');
    const media=path.join(dir,'motion.mp4');
    const probe=spawnSync(exe('ffprobe'),['-v','error','-show_streams','-of','json',media],{encoding:'utf8',windowsHide:true});assert.equal(probe.status,0,probe.stderr);
    const [v,...rest]=JSON.parse(probe.stdout).streams;assert.equal(rest.length,0);assert.equal(v.codec_name,'h264');assert.equal(v.width,width);assert.equal(v.height,height);assert.equal(v.r_frame_rate,'12/1');assert.equal(Number(v.nb_frames),48);assert.equal(Number(v.duration),4);
    for(const n of indices){
      const f=spawnSync(exe('ffmpeg'),['-v','error','-i',media,'-vf','select=eq(n\\,'+n+')','-frames:v','1','-y',path.join(dir,'native-frame-'+n+'.png')],{encoding:'utf8',windowsHide:true});assert.equal(f.status,0,f.stderr);
    }
    const script=`import sys,json,re,fitz
from pathlib import Path
from PIL import Image, ImageStat, ImageChops
d=Path(sys.argv[1]); pages={}; scores={}
for kind in ('dashboard','motion','document','slides'):
  with fitz.open(d/('original-'+kind+'.pdf')) as orig, fitz.open(d/(kind+'.pdf')) as got:
    assert len(orig)==len(got),(kind,len(orig),len(got))
    norm=lambda f: re.sub(r'\\s+',' ',' '.join(p.get_text() for p in f)).strip()
    x,y=norm(orig),norm(got)
    if x!=y:
      from difflib import SequenceMatcher
      raise AssertionError((kind,[(x[a:b],y[c:e]) for op,a,b,c,e in SequenceMatcher(None,x,y,autojunk=False).get_opcodes() if op!='equal'][:6]))
    assert all(abs(i-j)<1.1 for i,j in zip(orig[0].rect,got[0].rect))
    assert 'Fictional sample dataset' in y
    pages[kind]=len(got)
for n in (0,6,23,24,30,47):
  a=Image.open(d/f'frame-{n}.png').convert('RGB'); b=Image.open(d/f'native-frame-{n}.png').convert('RGB')
  mae=sum(ImageStat.Stat(ImageChops.difference(a,b)).mean)/3;scores[n]=round(mae,3)
  assert mae<4,(n,mae)
assert sum(ImageStat.Stat(ImageChops.difference(Image.open(d/'frame-0.png').convert('RGB'),Image.open(d/'frame-6.png').convert('RGB'))).mean)/3>1
print(json.dumps({'originalPdfPageCounts':pages,'frameMeanAbsoluteError':scores,'motionFrames':48,'profile':'1280x720 H264, 12fps, 4 seconds','originalHtmls':4}))
`;
    const verifier=spawnSync('python',['-c',script,dir],{encoding:'utf8',windowsHide:true});assert.equal(verifier.status,0,verifier.stderr);process.stdout.write(verifier.stdout);
  }else throw Error('Unsupported mode');
}finally{await service.close();}
