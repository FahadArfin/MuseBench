// Native-only explicit inherited launch identity. Ambient environment cannot
// activate this mode; the parent supplies the fixed guarded plan and its hashes.
import {readContinuationPlan} from './continuation-workload-fixture.mjs';
import {writeFile} from 'node:fs/promises';
import path from 'node:path';
export async function readNativeContinuationBinding({fixtureRoot,dataDir,file,planSha256,sourceSha256}){
 if(!/^[a-f0-9]{64}$/.test(planSha256??'')||!/^[a-f0-9]{64}$/.test(sourceSha256??''))throw Error('Explicit continuation launch hashes required');
 const binding=await readContinuationPlan({fixtureRoot,dataDir,file,target:'native'});
 if(binding.planSha256!==planSha256||binding.plan.sourceSha256!==sourceSha256)throw Error('Inherited continuation plan/source identity changed');
 return binding;
}
export async function publishContinuationSourceReady({binding,fixture,controller,dataDir,generation}){
 if(!fixture||!controller)throw Error('Continuation requires the actual shared source fixture');
 const historyCount=controller.readChatHistory({taskId:'fixture-history',limit:1}).total;
 if(historyCount!==10000)throw Error('Continuation source history count changed');
 const receipt={schemaVersion:1,scope:'current-continuation-source-owner-ready',pid:process.pid,profile:dataDir,generation,sessionId:binding.plan.sessionId,planSha256:binding.planSha256,sourceSha256:binding.plan.sourceSha256,historyCount,fixture:fixture.diagnostics(),selectedTaskId:controller.getState().task?.id};
 await writeFile(path.join(dataDir,'continuation-source-ready.json'),JSON.stringify(receipt)+'\n',{flag:'wx'});return receipt;
}
