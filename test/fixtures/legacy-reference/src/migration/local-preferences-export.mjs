import { createHash, randomUUID } from 'node:crypto';
import { lstat, mkdir, open, realpath } from 'node:fs/promises';
import path from 'node:path';
import { checkedPortablePreferences } from '../shared/portable-preferences.mjs';
import { PREFERENCES_KEY } from '../ui/preferences.mjs';
import { REGISTRY_FINGERPRINT } from './store-registry.mjs';

async function writeNew(file, bytes) {
  const handle = await open(file, 'wx', 0o600);
  try { await handle.writeFile(bytes); await handle.sync(); } finally { await handle.close(); }
}

export async function exportLocalPreferences(input, parent) {
  const prefs = checkedPortablePreferences(input);
  const base = path.resolve(parent), physical = await realpath(base);
  if (!path.isAbsolute(parent) || !(await lstat(base)).isDirectory()
      || (process.platform === 'win32' ? physical.toLowerCase() !== base.toLowerCase() : physical !== base)) {
    throw Error('Choose an ordinary directory for the preferences export.');
  }
  const id = randomUUID().replaceAll('-',''), root = path.join(base,'MuseBench-Preferences-'+id);
  const stage = path.join(root,'stages',id), name = 'settings-local-storage.json';
  const bytes = Buffer.from(JSON.stringify({[PREFERENCES_KEY]:JSON.stringify({...prefs,enterToSendVersion:1})}));
  await mkdir(root,{mode:0o700});
  await mkdir(path.join(stage,'data'),{recursive:true,mode:0o700});
  await writeNew(path.join(root,'.storage-owner.lock'),'');
  await writeNew(path.join(stage,'data',name),bytes);
  const manifest = {schemaVersion:1,transactionId:id,scope:Object.hasOwn(prefs,'autoPreviewFiles')?'portable-local-preferences-v2':'portable-local-preferences-v1',registryFingerprint:REGISTRY_FINGERPRINT,
    sourceGeneration:id,stageDirectory:stage,dbs:[],issues:[],references:{externalRoots:[]},
    assets:[{path:name,destination:'data/'+name,bytes:bytes.length,sha256:createHash('sha256').update(bytes).digest('hex'),
      storeId:'local-preferences-export',kind:'files',disposition:'explicit-export'}]};
  await writeNew(path.join(stage,'snapshot-manifest.json'),JSON.stringify(manifest));
  await writeNew(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}));
  return root;
}
