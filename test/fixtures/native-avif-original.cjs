// Decode bytes returned by the original selected-project file service in the bundled Chromium.
const {app,BrowserWindow,session}=require('electron');
const {readFile,writeFile,realpath}=require('node:fs/promises');
const {join,basename}=require('node:path');
const {createHash}=require('node:crypto');
const assert=require('node:assert/strict');
const dir=process.argv.find(arg=>arg.startsWith('--avif-dir='))?.slice(11);
assert.match(basename(dir),/^musebench-avif-[a-zA-Z0-9]+$/);
app.setPath('userData',join(dir,'original-profile'));
assert.equal(app.getPath('userData').toLowerCase(),join(dir,'original-profile').toLowerCase());
app.disableHardwareAcceleration();
app.commandLine.appendSwitch('disable-background-networking');
app.whenReady().then(async()=>{
 const {createFilePreview}=await import('../../electron/file-preview.mjs');
 const root=await realpath(join(dir,'project'));
 const service=createFilePreview({getState:()=>({activeProject:{id:'fixture-project',root},task:{id:'fixture-chat',projectId:'fixture-project'}}),assetRoot:root});
 session.defaultSession.webRequest.onBeforeRequest((request,resolve)=>resolve({cancel:/^https?:/i.test(request.url)}));
 const window=new BrowserWindow({show:false,webPreferences:{sandbox:true,contextIsolation:true,nodeIntegration:false}});
 const files=[];
 try{
  await window.loadFile(join(dir,'oracle.html'));
  const gifLoops=[];
  for(const name of ['repeat-two.gif','no-extension.gif']){
    const record=await service.open({taskId:'fixture-chat',path:name});
    const response=await service.handle(new Request(record.rawUrl));
    assert.equal(response.status,200);assert.equal(response.headers.get('Content-Type').split(';')[0],'image/gif');
    const bytes=Buffer.from(await response.arrayBuffer());
    const track=await window.webContents.executeJavaScript(`(async()=>{
      const data=Uint8Array.from(atob('${bytes.toString('base64')}'),c=>c.charCodeAt(0));
      const d=new ImageDecoder({type:'image/gif',data});await d.completed;await d.tracks.ready;
      try{const t=d.tracks.selectedTrack;const second=await d.decode({frameIndex:1});
        const evidence={frames:t.frameCount,animated:t.animated,repetitionCount:Number.isFinite(t.repetitionCount)?t.repetitionCount:String(t.repetitionCount),secondFrameDurationUs:second.image.duration};
        second.image.close();return evidence;
      }finally{d.close();}
    })()`);
    assert.equal(track.animated,true);assert.equal(track.frames,2);
    gifLoops.push({name,sha256:createHash('sha256').update(bytes).digest('hex'),...track});
  }
  await writeFile(join(dir,'original-gif.json'),JSON.stringify({chromium:process.versions.chrome,gifLoops},null,2),{flag:'wx'});
  for(const name of ['chart.avif','rotated.avif','alpha.avif']){
    const record=await service.open({taskId:'fixture-chat',path:name});assert.equal(record.kind,'image');
    const response=await service.handle(new Request(record.rawUrl));assert.equal(response.status,200);
    assert.equal(response.headers.get('Content-Type').split(';')[0],'image/avif');
    const raw=Buffer.from(await response.arrayBuffer());assert.deepEqual(raw,await readFile(join(root,name)));
    const output=await window.webContents.executeJavaScript(`(async()=>{
      const img = new Image(); img.src='data:image/avif;base64,${raw.toString('base64')}'; await img.decode();
      const canvas=document.createElement('canvas');canvas.width=img.naturalWidth;canvas.height=img.naturalHeight;
      const ctx=canvas.getContext('2d',{colorSpace:'srgb'});ctx.drawImage(img,0,0);
      return {width:canvas.width,height:canvas.height,pixels:Array.from(ctx.getImageData(0,0,canvas.width,canvas.height).data)};
    })()`);
    assert.deepEqual([output.width,output.height],name==='rotated.avif'?[48,64]:[64,48]);
    await writeFile(join(dir,name+'.rgba'),Buffer.from(output.pixels),{flag:'wx'});
    files.push({name,width:output.width,height:output.height,sourceSha256:createHash('sha256').update(raw).digest('hex'),
      rgbaSha256:createHash('sha256').update(Buffer.from(output.pixels)).digest('hex')});
  }
  await writeFile(join(dir,'original.json'),JSON.stringify({electron:process.versions.electron,chromium:process.versions.chrome,files,gifLoops},null,2),{flag:'wx'});
 }finally{service.close();window.destroy();}
 app.exit(0);
}).catch(error=>{console.error(error);app.exit(1);});
