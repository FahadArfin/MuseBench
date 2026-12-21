import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import path from 'node:path';
import {createSpacesClient} from '../../src/spaces/client.mjs';

const chunks=[];
for await (const chunk of process.stdin) chunks.push(chunk);
const invitation=Buffer.concat(chunks).toString();
const values=new Map();
const client=await createSpacesClient({
  dataDir:path.join(process.argv[2],'guest-client'),
  encrypt(value){const key=randomUUID(); values.set(key,value); return Buffer.from(key);},
  decrypt(bytes){return values.get(bytes.toString());},
  publishWork:async()=>({version:1,kind:'document',title:'Shared brief',sections:[{heading:'Notes',body:'Guest publication'}]}),
});
try {
  const joined=await client.dispatch({type:'join',invitation,displayName:'Guest editor'});
  assert.equal(joined.error,null);
  assert.equal(joined.snapshot.self.role,'editor');
  const shared=await client.dispatch({type:'publishWork',workId:randomUUID()});
  assert.equal(shared.error,null);
  process.stdout.write(JSON.stringify({id:joined.snapshot.self.id,page:shared.page.id}));
} finally {
  await client.close();
}
