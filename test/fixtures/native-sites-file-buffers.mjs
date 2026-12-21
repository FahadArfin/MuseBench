import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {basename,join} from 'node:path';
import {createSitesService} from '../../src/sites/index.mjs';

const [mode,directory,id]=process.argv.slice(2);
assert.match(basename(directory),/^ordinary-sites-[0-9a-f-]{36}$/i);
const sites=await createSitesService({dataDir:join(directory,'source-data','sites')});
const send=async action=>{const state=await sites.dispatch(action);assert.equal(state.error,null);return state;};
const head='<h1>ORIGINAL</h1>🌙\r\n';
const tail='\r\n<!-- untouched tail Ω -->';
const large=head+'q'.repeat(5*1024*1024-Buffer.byteLength(head+tail))+tail;
const digest=s=>createHash('sha1').update(s).digest('hex');
try{
  if(mode==='seed'){
    let s=await send({type:'create',title:'Original large draft',template:'portfolio'});
    s=await send({type:'saveFile',path:'index.html',text:large});
    await send({type:'saveFile',path:'styles.css',text:'body { color: black; }\n'});
    s=await send({type:'saveVersion',label:'Original full-sized source'});
    console.log(JSON.stringify({id:s.site.id,version:s.versions[0].id,sha1:digest(large)}));
  }else{
    assert.equal(sites.getState().site.id,id);
    if(mode==='changed'){
      const external=large.replace('ORIGINAL','EXTERNAL');
      assert.equal((await sites.readFile('index.html')).text,external);
      console.log(JSON.stringify({sha1:digest(external)}));
    }else{
      assert.equal(mode,'verify');
      const desired=large.replace('ORIGINAL','REPLACED');
      assert.equal((await sites.readFile('index.html')).text,desired);
      assert.equal((await sites.readFile('styles.css')).text,'body { color: teal; }\n');
      const {versions}=sites.getState();assert.equal(versions.length,1);
      console.log(JSON.stringify({sha1:digest(desired),version:versions[0].id,bytes:Buffer.byteLength(desired)}));
    }
  }
}finally{await sites.close();}
