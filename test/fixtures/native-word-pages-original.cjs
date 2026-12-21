// Observe the original Word renderer on a hidden window with a disposable disk profile.
const {app, BrowserWindow, session}=require('electron');
const assert=require('node:assert/strict');
const {readFile,realpath,writeFile}=require('node:fs/promises');
const path=require('node:path');
const dir=process.argv.find(a=>a.startsWith('--word-dir='))?.slice('--word-dir='.length);
assert(dir && path.isAbsolute(dir) && /^musebench-word-pages-[A-Za-z0-9]+$/.test(path.basename(dir)));
app.setPath('userData',path.join(dir,'browser'));
app.disableHardwareAcceleration();
app.whenReady().then(async()=>{
  const {createFilePreview}=await import('../../electron/file-preview.mjs');
  const root=await realpath(path.join(dir,'project'));
  const original=createFilePreview({getState:()=>({activeProject:{id:'w',root},task:{id:'t',projectId:'w'}}),assetRoot:root});
  session.defaultSession.webRequest.onBeforeRequest((r,reply)=>reply({cancel:/^(https?|ws|wss):/i.test(r.url)}));
  session.defaultSession.setPermissionRequestHandler((_w,_p,cb)=>cb(false));
  const win=new BrowserWindow({show:false,width:1400,height:1000,webPreferences:{sandbox:true,contextIsolation:true,nodeIntegration:false}});
  const results={electron:process.versions.electron,chromium:process.versions.chrome,files:{}};
  try {
    await win.loadFile(path.join(dir,'page.html'));
    for(const name of ['portrait-landscape.docx','continuous.docx','notes-and-styles.docx']){
      const doc=await original.open({taskId:'t',path:name});
      const raw=Buffer.from(await (await original.handle(new Request(doc.rawUrl))).arrayBuffer());
      assert.deepEqual(raw,await readFile(path.join(root,name)));
      const body=await win.webContents.executeJavaScript(`(async()=>{
        const host=document.getElementById('paper');
        host.replaceChildren();
        const bytes=Uint8Array.from(atob('${raw.toString('base64')}'),c=>c.charCodeAt(0));
        await docx.renderAsync(bytes,host,host,{className:'docx',inWrapper:true,breakPages:true,ignoreLastRenderedPageBreak:false,renderHeaders:true,renderFooters:true,renderFootnotes:true,renderEndnotes:true,renderAltChunks:false,useBase64URL:true,ignoreFonts:false});
        return [...host.querySelectorAll('.docx-wrapper>section.docx')].map(s=>{
          const css=getComputedStyle(s);
          return {width:parseFloat(css.width),height:parseFloat(css.minHeight),padding:[css.paddingTop,css.paddingRight,css.paddingBottom,css.paddingLeft].map(parseFloat),
            header:s.querySelector('header')?.innerText||'',footer:s.querySelector('footer')?.innerText||'',
            paragraphs:[...s.querySelectorAll('article p')].map(p=>p.innerText),
            listRules:[...s.querySelectorAll('article p[class*="docx-num-"]')].map(p=>({text:p.innerText,marker:getComputedStyle(p,'::before').content,counter:getComputedStyle(p,'::before').counterIncrement}))};
        });
      })()`);
      assert(body.length && body.length<8);
      results.files[name]={revision:doc.revision,pages:body};
      await original.command({type:'close',taskId:'t',token:doc.token});
    }
    await writeFile(path.join(dir,'original.json'),JSON.stringify(results,null,2),{flag:'wx'});
  } finally {original.close();win.destroy();}
  app.exit(0);
}).catch(e=>{console.error(e);app.exit(1)});
