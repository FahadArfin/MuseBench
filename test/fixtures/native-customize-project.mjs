import assert from 'node:assert/strict';
import {join,basename,dirname} from 'node:path';
import {mkdir,readFile,writeFile,realpath} from 'node:fs/promises';
import {createExtensionReview} from '../../src/runtime/extension-review.mjs';
import {settingsMcp,mcpTransport} from '../../src/runtime/project-mcp.mjs';
import {readProjectDiscoveryDeclarations} from '../../src/compat/ordinary-project-declarations.mjs';
const [mode,data,projects,home]=process.argv.slice(2);
assert.equal(basename(dirname(data)),'cold-customize');
const selected=await realpath(join(projects,'Selected')),sibling=await realpath(join(projects,'Sibling'));
const env={USERPROFILE:home,HOME:home};
const review=createExtensionReview({dataDir:data,profile:home,platform:'win32',environment:env});
const slot=join(data,'extension-reviews.json');
const doc=async()=>JSON.parse(await readFile(slot,'utf8'));
if(mode==='seed'){
  const configDir=join(home,'.config','muse');await mkdir(configDir,{recursive:true});
  const configured={mcp_servers:{'docs-service':{transport:'streamable_http',url:'https://example.invalid/mcp',enabled:false}}};
  await writeFile(join(configDir,'settings.json'),JSON.stringify(configured));
  const server=settingsMcp(configured).servers['docs-service'];
  let plain=true;
  for(const folder of [selected,sibling]){
    await writeFile(join(folder,'AGENTS.md'),'Only the selected fixture project.\n');
    try{
      const snapshot=await review.projectState(folder);
      await review.approveProject(folder,snapshot.fingerprint);
    }catch(error){
      if(!String(error.message).includes('Ancestor instructions require broader trust support'))throw error;
      plain=false;
    }
    const names=folder===selected?{Notes:{type:'stdio',command:'inert-local-description'},'private-token':{type:'stdio',command:'never-start-this'}}:{Sibling:{type:'stdio',command:'inert-description'}};
    await writeFile(join(folder,'.mcp.json'),JSON.stringify({mcpServers:names}));
    await mkdir(join(folder,'.git'),{recursive:true});
    const mcp=await review.projectMcpState(folder);
    await review.approveProjectMcp(folder,mcp.revision);
  }
  const store=join(home,'.local','share','muse','plugins'),pkg=join(store,'cache','sample');
  await mkdir(join(pkg,'.muse-plugin'),{recursive:true});
  await writeFile(join(store,'installed.json'),JSON.stringify({plugins:{'docs-local':{id:'docs-local',enabled:true,version:'1.0.0',cache_path:'plugins/cache/sample'}}}));
  await writeFile(join(pkg,'.muse-plugin','plugin.json'),JSON.stringify({id:'docs-local',capabilities:{skills:['guide1','guide2']}}));
  assert.ok(Object.hasOwn((await review.pluginState()).records,'docs-local'));
  const {rows,withheld}=await readProjectDiscoveryDeclarations(selected);
  console.log(JSON.stringify({rows,withheld,plain,transport:mcpTransport(server),origin:new URL(server.url).origin}));
}else if(mode==='independent'){
  const current=await doc();
  current.unrelated={opaque:'preserve me',version:123};
  await writeFile(slot,JSON.stringify(current,null,2)+'\n');
}else{
  const current=await doc();
  assert.equal(current.unrelated.opaque,'preserve me');
  assert.equal((await review.projectMcpState(sibling)).reviewed,true);
  const expected=mode==='retained';
  if(Object.hasOwn(current.projects??{},sibling)){
    assert.equal((await review.projectState(sibling)).reviewed,true);
    assert.equal((await review.projectState(selected)).reviewed,expected);
  }
  assert.equal((await review.projectMcpState(selected)).reviewed,expected);
  console.log('ok');
}
