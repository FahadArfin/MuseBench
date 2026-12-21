import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DEFAULT_PREFERENCES, readPreferences, writePreferences, PREFERENCES_KEY} from '../../src/ui/preferences.mjs';
import {checkedPortablePreferences, selectPortablePreferences} from '../../src/shared/portable-preferences.mjs';
import {exportLocalPreferences} from '../../src/migration/local-preferences-export.mjs';

const [action, dir] = process.argv.slice(2);
const original = {theme:'light',textSize:'large',font:'mono',transcriptWidth:'wide',reducedMotion:true,sidebarCollapsed:true,enterToSend:false,showPredictions:false};
const desktop = {autoPreviewFiles:false,notifyCompletion:true,notifyAttention:true,notificationSound:true};

if (action === 'seed' || action === 'seed-legacy') {
  const local = new Map();
  const storage = {getItem:key=>local.get(key)??null,setItem:(key,value)=>local.set(key,value)};
  assert.ok(writePreferences({...original,...desktop,defaultApproval:'never',musePredictions:true},storage));
  const raw = JSON.parse(storage.getItem(PREFERENCES_KEY));
  raw.other = 'fixture-private-value';
  storage.setItem(PREFERENCES_KEY,JSON.stringify(raw));
  local.set('other-storage-key','fixture-private-value');
  const source = readPreferences(storage);
  assert.equal(source.defaultApproval,'never');
  assert.equal(source.musePredictions,true);
  const prior = new Map(local);
  assert.throws(()=>checkedPortablePreferences({...original,approval:true}));
  assert.throws(()=>checkedPortablePreferences({...original,notificationSound:true}));
  assert.throws(()=>checkedPortablePreferences({...original,...desktop,notifyAttention:1}));
  const selected = action === 'seed-legacy' ? original : selectPortablePreferences(source);
  const root = await exportLocalPreferences(selected,dir);
  assert.deepEqual(local,prior);
  process.stdout.write(JSON.stringify(root));
} else if (action === 'read' || action === 'read-legacy-values') {
  const envelope = JSON.parse(await readFile(join(dir,'settings-local-storage.json'),'utf8'));
  assert.deepEqual(Object.keys(envelope),[PREFERENCES_KEY]);
  const raw = JSON.parse(envelope[PREFERENCES_KEY]);
  const extended = Object.hasOwn(raw,'autoPreviewFiles');
  const defaults = Object.fromEntries(Object.keys(desktop).map(key=>[key,DEFAULT_PREFERENCES[key]]));
  const expected = action === 'read-legacy-values' || !extended ? defaults : desktop;
  assert.deepEqual(raw,{...original,...(extended?expected:{}),enterToSendVersion:1});
  const value = readPreferences({getItem:key=>envelope[key]??null});
  assert.deepEqual(selectPortablePreferences(value),{...original,...expected});
  assert.equal(value.defaultApproval,'ask');
  assert.equal(value.musePredictions,false);
} else throw Error('Unsupported preference fixture action');
