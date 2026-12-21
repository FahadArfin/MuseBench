import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {basename,join} from 'node:path';
import {readSiteSetup,saveSiteSetup} from '../../src/ui/sites-local-setup.mjs';

const [action,fixture,id,versionId]=process.argv.slice(2);
assert.match(basename(fixture),/^ordinary-sites-[0-9a-f-]{36}$/i);
const leaf=join(fixture,'source-data','settings-local-storage.json');
const outer=action==='seed'?{}:JSON.parse(await readFile(leaf,'utf8'));
const storage={getItem:key=>outer[key]??null,setItem:(key,value)=>{outer[key]=value;}};
const sibling={audience:'unlisted',domain:'sibling.example.com',discoverable:false,versionId:'version-sibling'};
if(action==='seed'){
  saveSiteSetup(storage,id,{audience:'public',domain:'old.example.com',discoverable:true,versionId:'removed-version'});
  saveSiteSetup(storage,'site-sibling',sibling);
  outer['musebench.preferences.v1']='{"theme":"dark","unknownField":{"value":7}}';
  await writeFile(leaf,JSON.stringify(outer));
}else if(action==='change'){
  outer['unrelated-concurrent-value']='keep exact';
  storage.setItem('musebench.sites.setup.v1:'+id,'{broken');
  await writeFile(leaf,JSON.stringify(outer));
}else{
  assert.equal(action,'verify');
  assert.equal(outer['unrelated-concurrent-value'],'keep exact');
  assert.equal(outer['musebench.preferences.v1'],'{"theme":"dark","unknownField":{"value":7}}');
  assert.deepEqual(readSiteSetup(storage,'site-sibling'),{value:sibling,warning:''});
  assert.deepEqual(readSiteSetup(storage,id),{value:{audience:'public',domain:'launch.example.com',discoverable:true,versionId},warning:''});
}
