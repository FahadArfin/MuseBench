// Closed native service contract. Context/grants are supplied by the host, never a page.
export const WORK_CHUNK_BYTES = 64 * 1024;
export const WORK_INLINE_BYTES = 128 * 1024;
const LIBRARY_ITEM_FIELDS=['id','title','team','kind','createdAt','updatedAt','demo','documentVersion','documentRevision'];
export function projectWorkLibraryItem(item){
  return Object.fromEntries(LIBRARY_ITEM_FIELDS.filter(key=>item[key]!==undefined).map(key=>[key,structuredClone(item[key])]));
}
export const WORK_COMMAND_FIELDS = Object.freeze({
  create:['kind','title','team'], select:['itemId'], rename:['itemId','expectedRevision','title'],
  duplicate:['itemId','title'], versions:['itemId'], checkpoint:['itemId','name','revision'],
  restore:['itemId','revision','expectedRevision'], conversionReport:['itemId'], convertLegacy:['itemId'],
  convert:['itemId','targetKind','options','selection','preview'],convertArtifact:['itemId','selection','targetKind'],
  packageExport:['itemId','revision','includeHistory'],packageImport:[],importOffice:['kind','itemId','reviewToken','accept','reference'],
  sources:['itemId'],importSources:['itemId'],mediaDerivative:['itemId','assetId','kind'],mediaDerivatives:['itemId','assetId'],
  propose:['itemId','revision','selection','instruction','sourceIds'],proposals:['itemId','proposalId'],
  applyProposal:['itemId','proposalId','expectedRevision'],discardProposal:['itemId','proposalId'],stopProposal:['itemId','proposalId'],
  templates:['action','itemId','templateId','favorite','title','category'],brands:['action','kit','brandId','itemId'],
  assets:['itemId','action','assetId','favorite'],importAssets:['itemId'],renameAsset:['itemId','assetId','name'],removeAsset:['itemId','assetId'],relinkAsset:['itemId','assetId'],
  jobs:['itemId'],cancelJob:['itemId','jobId'],retryJob:['itemId','jobId'],openJob:['itemId','jobId'],
  exportCapabilities:['itemId'],export:['itemId','revision','format','settings'],
  present:['itemId','slideIndex','displayId'],presenterSlide:['itemId','index'],closePresenter:['itemId'],
});
export const WORK_COMMANDS = Object.freeze({
  'work.item.command':['create','select','rename','duplicate','versions','checkpoint','restore','conversionReport','convertLegacy','convert','convertArtifact','packageExport','packageImport','importOffice','sources','importSources','mediaDerivative','mediaDerivatives','propose','proposals','applyProposal','discardProposal','stopProposal'],
  'work.templates.command':['templates'],'work.assets.command':['assets','importAssets','renameAsset','removeAsset','relinkAsset'],
  'work.brands.command':['brands'],'work.jobs.command':['jobs','cancelJob','retryJob','openJob','exportCapabilities','export','present','presenterSlide','closePresenter'],
});
const FIELDS = Object.freeze({
  'work.library.read':['revision','cursor','pageSize','query','kind','sort','libraryView'],
  'work.document.read':['itemId','revision','inlineBudget'], 'work.document.readChunk':['handle','cursor'],
  'work.document.commit':['itemId','expectedRevision','operations','origin'],
  'work.document.transfer.begin':['itemId','expectedRevision','totalBytes','sha256','origin'],
  'work.document.transfer.chunk':['handle','cursor','text'],
  'work.document.transfer.commit':['handle'], 'work.document.transfer.cancel':['handle'],
});
export const WORK_METHODS = Object.freeze([...Object.keys(FIELDS),...Object.keys(WORK_COMMANDS)]);
export function workFault(code,message,details={}) {return Object.assign(new Error(message),{code,...details});}
export function validateWorkRequest(method,input) {
  if(!WORK_METHODS.includes(method)||!input||typeof input!=='object'||Array.isArray(input))throw workFault('rejected','Unsupported Work method or parameters.');
  const fields=FIELDS[method]??(WORK_COMMANDS[method]?.includes(input.type)?['type',...WORK_COMMAND_FIELDS[input.type]]:null);
  if(!fields||Object.keys(input).some(k=>!fields.includes(k)))throw workFault('rejected','Unknown Work command or fields.');
  for(const key of ['revision','expectedRevision','cursor','totalBytes','inlineBudget','pageSize','slideIndex','index'])if(input[key]!==undefined&&key!=='cursor'&&!(method==='work.library.read'&&key==='revision')&&(!Number.isSafeInteger(input[key])||input[key]<0))throw workFault('rejected','Invalid Work numeric field.');
  for(const key of ['itemId','handle','jobId','templateId','brandId','assetId','reviewToken'])if(input[key]!==undefined&&(typeof input[key]!=='string'||!input[key]||input[key].length>256||input[key].includes('\0')))throw workFault('rejected','Invalid Work identity.');
  if(input.pageSize!==undefined&&(input.pageSize<1||input.pageSize>100))throw workFault('rejected','Work pages contain 1 to 100 items.');
  if(input.inlineBudget!==undefined&&(input.inlineBudget<1||input.inlineBudget>WORK_INLINE_BYTES))throw workFault('rejected','Invalid inline document budget.');
  if(input.origin!==undefined&&!['user','muse','import','restore'].includes(input.origin))throw workFault('rejected','Invalid edit origin.');
  if(input.type==='templates'&&!['list','save','favorite','remove','create'].includes(input.action??'list'))throw workFault('rejected','Unknown template action.');
  if(input.type==='brands'&&!['list','save','remove','prepare'].includes(input.action??'list'))throw workFault('rejected','Unknown brand action.');
  if(input.type==='assets'&&!['list','favorite','use'].includes(input.action??'list'))throw workFault('rejected','Unknown asset action.');
  if(input.query!==undefined&&(typeof input.query!=='string'||input.query.length>500))throw workFault('rejected','Invalid library query.');
  if(input.libraryView!==undefined&&(typeof input.libraryView!=='string'||!/^[a-zA-Z0-9_-]{1,64}$/.test(input.libraryView)))throw workFault('rejected','Invalid Work library view.');
  if(input.sort!==undefined&&!['updated','title','created'].includes(input.sort))throw workFault('rejected','Invalid library sort.');
  if(method==='work.library.read'&&input.revision!==undefined&&(typeof input.revision!=='string'||!/^(0|[1-9][0-9]{0,19})$/.test(input.revision)))throw workFault('rejected','Invalid library revision.');
  if(method==='work.library.read'&&input.kind!==undefined&&!['design','image','slides','document','video','motion','dashboard'].includes(input.kind))throw workFault('rejected','Invalid library kind.');
  if(input.type==='mediaDerivative'&&!['thumbnail','waveform','proxy'].includes(input.kind))throw workFault('rejected','Unknown media derivative.');
  if(input.type==='export'&&!['png','jpeg','jpg','webp','pdf','json','pptx','docx','mp4','gif','srt','vtt'].includes(input.format))throw workFault('rejected','Unknown export format.');
  return input;
}
export function isWorkMutation(method,params) {
  if(method==='work.document.commit'||method.startsWith('work.document.transfer.'))return true;
  if(!WORK_COMMANDS[method])return false;
  if(['versions','sources','conversionReport','mediaDerivatives','proposals','jobs','exportCapabilities'].includes(params.type))return false;
  return !(['templates','brands','assets'].includes(params.type)&&(params.action??'list')==='list');
}
