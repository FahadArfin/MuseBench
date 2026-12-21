import {openMigrationFixture} from '../../src/migration/contracts.mjs';
import {openNativeFixtureStorage} from '../../src/migration/storage-facade.mjs';
import {recoverFixtureProfilePointerCold} from '../../src/migration/stage.mjs';
const [root,pointerStageId,sourceStageId]=process.argv.slice(2),fixtureCapability=openMigrationFixture(root);
const host=await openNativeFixtureStorage(fixtureCapability,{recoveryOnly:true});
try{const result=await recoverFixtureProfilePointerCold({fixtureCapability,lease:host.lease,pointerStageId,sourceStageId});process.stdout.write(JSON.stringify({ok:true,result}));}
catch(error){process.stdout.write(JSON.stringify({ok:false,code:error.code??'UNKNOWN'}));}
finally{await host.close();}
