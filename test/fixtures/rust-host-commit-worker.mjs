// Test-only failure seam: commit through the actual controller, then withhold receipt.
import path from 'node:path';
import {openFixtureController,createRustHost} from '../../src/compat/rust-host.mjs';
import {createRustHostAdapter} from '../../src/compat/rust-host-adapter.mjs';
const [fixtureRoot,dataDir,generation]=process.argv.slice(2);
const handle=await openFixtureController({fixtureRoot,dataDir,generation,ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY});
for(const action of [{type:'openProject',path:path.join(fixtureRoot,'project')},{type:'newTask',request:'Commit fixture',mode:'manual'}]){const result=await handle.controller.dispatch(action);if(result.error)throw Error(result.error);}
const adapter=createRustHostAdapter({controller:handle.controller,generation});
createRustHost({adapter:{...adapter,async draftSave(input){await adapter.draftSave(input);process.send({kind:'committed'});await new Promise(()=>{});},async close(){await adapter.close();await handle.close();}},generation,input:process.stdin,output:process.stdout});
process.send({kind:'ready'});
