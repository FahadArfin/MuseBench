import {randomUUID} from 'node:crypto';
import {writeFile,lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {validateRenderRequest} from '../src/shared/native-work-render-protocol.mjs';
import {createWorkDesignExporter} from './work-design-export.mjs';
import {exportDocumentPdf} from './work-docx-export.mjs';
import {decodeWorkRaster} from './work-image-decoder.mjs';
import {renderWorkVideo} from './work-video-export.mjs';
import {renderWorkMotion} from './work-motion-export.mjs';
import {createWorkPresenter} from './work-presenter.mjs';
import {createOfficeReferenceDeck} from './work-office-reference.mjs';

export const WORK_RENDER_HELPER_MANIFEST=Object.freeze({
  nodeEntry:'src/compat/work-render-worker.mjs',nodeFactory:'createWorkRenderWorker',nodeCapabilities:['pptx','docx'],
  electronEntry:'electron/work-render-worker.mjs',electronFactory:'createRetainedWorkRenderer',
  electronCapabilities:['scene-raster','scene-pdf','document-pdf','raster-decode','video-encode','motion-frames','presenter','office-reference'],
  requestFields:['generation','jobId','capability','snapshotGrant','assetGrants','outputGrant','settings'],
  hostOnly:['authority','privateProfile','verified snapshot and assets','private staging destination','mediaCapabilities','waitForPresenterClose','stageReferenceAsset','referenceReport','OS job cleanup receipt'],
  close:'Abort active request; await fixed helper receipt; close all helper windows; host confirms owned Windows job has zero descendants. Exit code alone is unknown.',
  remoteNetwork:false,pageBridge:false,normalApplicationEntry:false,
});

/** Minimal retained Electron helper, imported by the fixed native host bootstrap.
 * No CLI module/path/script/HTML evaluator exists. Its inputs below are host objects,
 * after native grant resolution, not a page request. It deliberately cannot attest
 * Windows process cleanup: the parent launcher supplies that separate receipt.
 */
export async function createRetainedWorkRenderer({electron,privateProfile,mediaCapabilities,
  waitForPresenterClose,stageReferenceAsset,referenceReport}={}) {
  const {app,BrowserWindow:NativeWindow,screen,nativeImage}=electron??{};
  if(!app||typeof NativeWindow!=='function'||!path.isAbsolute(privateProfile??''))throw Error('Dedicated Electron helper runtime required.');
  const info=await lstat(privateProfile);
  if(!info.isDirectory()||info.isSymbolicLink()||path.resolve(await realpath(privateProfile))!==path.resolve(privateProfile))throw Error('Private helper profile changed.');
  if(app.isReady()) {if(path.resolve(app.getPath('userData'))!==path.resolve(privateProfile))throw Error('Normal app profile cannot host render worker.');}
  else {app.setPath('userData',privateProfile);app.setPath('sessionData',privateProfile);}
  await app.whenReady();
  const windows=new Set();let closed=false,busy=false;
  class WorkerWindow extends NativeWindow {
    constructor(options={}) {
      super({...options,webPreferences:{...options.webPreferences,partition:`work-render-${randomUUID()}`,preload:undefined,nodeIntegration:false,nodeIntegrationInWorker:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false,plugins:false}});
      windows.add(this);this.once('closed',()=>windows.delete(this));
      const web=this.webContents;
      web.setWindowOpenHandler(()=>({action:'deny'}));
      for(const event of ['will-navigate','will-redirect','will-attach-webview'])web.on(event,e=>e.preventDefault());
      web.session.setPermissionRequestHandler((_web,_permission,callback)=>callback(false));
      web.session.setPermissionCheckHandler(()=>false);
      web.session.on('will-download',event=>event.preventDefault());
      web.session.webRequest.onBeforeRequest((details,callback)=>callback({cancel:!/^data:(text\/html|image\/|font\/)/.test(details.url)}));
    }
  }
  const destroyWindows=()=>{for(const window of windows)if(!window.isDestroyed())window.destroy();};
  const designer=createWorkDesignExporter({BrowserWindow:WorkerWindow});
  return {
    async run({request:input,document,assets,destinationPath,resolveAsset,signal}) {
      const request=validateRenderRequest(input);
      if(closed||busy)throw Error('Retained helper closed or busy.');
      if(!WORK_RENDER_HELPER_MANIFEST.electronCapabilities.includes(request.capability))throw Error('Not an Electron capability.');
      signal?.throwIfAborted();busy=true;signal?.addEventListener('abort',destroyWindows,{once:true});
      const started=performance.now();let result;
      try {
        const common={document,destinationPath,resolveAsset,signal,settings:request.settings,BrowserWindow:WorkerWindow};
        switch(request.capability) {
          case 'scene-raster': case 'scene-pdf':
            result=await designer.export({...common,filePath:destinationPath,format:request.capability==='scene-pdf'?'pdf':request.settings.format??'png'});break;
          case 'document-pdf':result=await exportDocumentPdf(common);break;
          case 'raster-decode': {
            const record=document.assets.find(asset=>asset.id===request.settings.assetId),asset=assets.get(request.settings.assetId);
            if(!record||!asset)throw Error('Granted raster required.');
            const decoded=await decodeWorkRaster({BrowserWindow:WorkerWindow,buffer:asset.bytes,width:record.width,height:record.height,mediaType:asset.mediaType,maxThumbnailSize:request.settings.maxThumbnailSize});
            signal?.throwIfAborted();
            const thumbnail=nativeImage?.createFromBuffer(decoded.thumbnail);
            if(!thumbnail||thumbnail.isEmpty())throw Error('Thumbnail decode failed.');
            const size=thumbnail.getSize();await writeFile(destinationPath,decoded.thumbnail);
            result={format:'png',width:size.width,height:size.height,sourceWidth:decoded.width,sourceHeight:decoded.height};break;
          }
          case 'video-encode': case 'motion-frames': {
            // Capability discovery and executable provenance belong to the host; no ambient PATH discovery.
            if(!mediaCapabilities?.available)throw Error('Verified media capabilities unavailable.');
            const render=request.capability==='video-encode'?renderWorkVideo:renderWorkMotion;
            result=await render({...common,capabilities:mediaCapabilities});break;
          }
          case 'presenter': {
            if(typeof waitForPresenterClose!=='function'||!screen?.getAllDisplays().some(display=>display.id===request.settings.displayId))throw Error('Native presenter lifetime or display grant unavailable.');
            const presenter=createWorkPresenter({BrowserWindow:WorkerWindow,screen,resolveAsset});
            try {
              await presenter.open({document,index:request.settings.index??0,displayId:request.settings.displayId});
              const receipt=await waitForPresenterClose({request,presenter,signal});
              if(receipt?.confirmed!==true)throw Error('Presenter lifetime unconfirmed.');
              result={format:'json',presentationClosed:true};await writeFile(destinationPath,JSON.stringify(result));
            }finally{presenter.close();}
            break;
          }
          case 'office-reference': {
            if(typeof stageReferenceAsset!=='function'||typeof referenceReport!=='function')throw Error('Private reference staging authority unavailable.');
            const reference=await createOfficeReferenceDeck({...common,report:await referenceReport(request),importAsset:value=>stageReferenceAsset(request,value)});
            await writeFile(destinationPath,JSON.stringify(reference));result={format:'json',warnings:['Flattened supported-subset reference; original Office content remains authoritative.']};break;
          }
          default:throw Error('Unknown fixed render capability.');
        }
        signal?.throwIfAborted();
        return {result,toolVersions:{electron:process.versions.electron??'unverified',chromium:process.versions.chrome??'unverified',...(mediaCapabilities?.toolVersion?{ffmpeg:mediaCapabilities.toolVersion}:{})},
          timings:{retainedEngineMs:performance.now()-started},windowsDestroyed:true};
      }finally {destroyWindows();signal?.removeEventListener('abort',destroyWindows);busy=false;}
    },
    close(){closed=true;designer.close();destroyWindows();return {windowsDestroyed:windows.size===0,confirmed:false};},
  };
}
