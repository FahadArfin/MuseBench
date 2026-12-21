import {readdirSync, lstatSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {checkedFixturePath,inspectFixtureCapability,FIXTURE_MARKER,StorageError,MAX_RESPONSE_BYTES} from './contracts.mjs';

const entry=(storeId,kind,relativePaths,owner,formatVersion,disposition='snapshot',required=true)=>Object.freeze({storeId,kind,relativePaths:Object.freeze(relativePaths),owner,formatVersion,disposition,required});
// Relative locations come from parity.md and their source owners. Paths identify
// stores, not permissions; encrypted/Chromium bytes are never parsed here.
export const STORE_REGISTRY=Object.freeze([
 entry('controller','sqlite',['musebench.sqlite'],'controller',null),
 entry('work-controller','sqlite',['work/controller/musebench.sqlite'],'work',null),
 entry('sites-controller','sqlite',['sites/generation/controller/musebench.sqlite'],'sites',null),
 entry('spaces-hub','sqlite',['spaces/hub/spaces.sqlite'],'spaces',null),
 entry('work-documents','files',['work/manifest.json','work/artifacts','work/documents'],'work',null),
 entry('work-assets','files',['work/studio/assets','work/studio/templates','work/studio/brands','work/studio/conversion-reports','work/studio/media-cache'],'work-studio',null),
 entry('work-journals','files',['work/studio/journals','work/studio/provider-jobs.json'],'work-studio',null),
 entry('work-jobs','files',['work/studio/jobs'],'work-studio',null),
 entry('source-objects','files',['source-objects','file-reviews','work/controller/source-objects','work/controller/file-reviews','sites/generation/controller/source-objects','sites/generation/controller/file-reviews'],'controller',null),
 entry('code-images','files',['code-images','work/controller/code-images','sites/generation/controller/code-images'],'controller',null),
 entry('sites-library','files',['sites/library.json','sites/generation/manifest.json'],'sites',1),
 entry('sites-bundles','files',['sites/bundles'],'sites',1),
 entry('finance','encrypted',['work/finance/finance.bin'],'finance',1,'reauth-required'),
 entry('browser-login','encrypted',['browser-login.bin','Partitions','Cookies','Network'],'browser',null,'reauth-required'),
 entry('code-billing','encrypted',['code-billing.bin'],'code-billing',1,'reauth-required'),
 entry('discovery-oauth','encrypted',['discovery-oauth.bin'],'discovery-oauth',1,'reauth-required'),
 entry('spaces-connections','encrypted',['spaces/connections.bin'],'spaces',1,'reauth-required'),
 entry('sites-hosting','encrypted',['sites/hosting.bin'],'sites',1,'reauth-required'),
 entry('mobile-pairing','encrypted',['mobile-devices.bin'],'mobile',1,'reauth-required'),
 entry('native-control','ephemeral',['native-control/connection.json'],'native-control',1,'regenerate',false),
 entry('preferences','files',['Local Storage','Session Storage','Preferences','Local State','background-engine.json','file-editor.json','meta-chat-pins.json','spaces/hub.json'],'electron',null,'preserve-opaque'),
 entry('external-references','external',[],'projects-worktrees-cli',null,'external-reference'),
 entry('other-preserved','files',['native-control/settings.json','native-control/http-grant.json','desktop-assist.json','extension-reviews.json','skill-imports.json','catalog-installations.json','skill-drafts','hook-presets.json','hook-presets.lock','extension-catalog-cache','catalog-staging','empty-git-hooks'],'legacy-services',null,'preserve-opaque'),
]);
export const REGISTRY_FINGERPRINT=createHash('sha256').update(JSON.stringify(STORE_REGISTRY)).digest('hex');
// Infrastructure is owned by the native capability, never profile payload.
export const SNAPSHOT_INFRASTRUCTURE=Object.freeze([FIXTURE_MARKER,'.storage-owner.lock','stages']);
export function classifySnapshotPath(relative){
 if(typeof relative!=='string'||!relative||relative.split('/').some(p=>!p||p==='.'||p==='..'||p.includes('\\')||p.includes(':')))throw new StorageError('PATH_UNSAFE');
 return STORE_REGISTRY.find(s=>s.relativePaths.some(p=>relative===p||relative.startsWith(p+'/')))
  ??Object.freeze({storeId:'unknown',kind:'files',disposition:'preserve-opaque',required:false});
}
export function inventoryProfile(capability){
 const {root,fixtureId}=inspectFixtureCapability(capability),unknownPaths=[];let entries=0;
 const known=STORE_REGISTRY.flatMap(s=>s.relativePaths);
 function walk(relative='',depth=0){
  if(depth>32)throw new StorageError('INVALID');
  for(const name of readdirSync(checkedFixturePath(root,relative)).sort()){
   if(++entries>10000)throw new StorageError('INVALID');
   const child=relative?`${relative}/${name}`:name, full=checkedFixturePath(root,child),stat=lstatSync(full);
   if(SNAPSHOT_INFRASTRUCTURE.includes(child))continue;
   // WAL/SHM are part of the corresponding DB owner, never independent settings.
   if(known.some(p=>child===p||child.startsWith(p+'/')||p.endsWith('.sqlite')&&(child===p+'-wal'||child===p+'-shm')))continue;
   if(stat.isDirectory()&&known.some(p=>p.startsWith(child+'/')))walk(child,depth+1);
   else unknownPaths.push(child);
  }
 }
 walk();
 const result={schemaVersion:1,fixtureId,registryFingerprint:REGISTRY_FINGERPRINT,stores:STORE_REGISTRY,unknownPaths};
 if(Buffer.byteLength(JSON.stringify(result))>MAX_RESPONSE_BYTES)throw new StorageError('INVALID');
 return result;
}
