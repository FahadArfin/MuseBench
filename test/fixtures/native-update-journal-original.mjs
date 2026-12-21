import {writeFile} from 'node:fs/promises';
import {openMigrationFixture} from '../../src/migration/contracts.mjs';
import {STORE_REGISTRY} from '../../src/migration/store-registry.mjs';
import {createProfileQuiescence,createSnapshotAdmission} from '../../src/migration/quiescence.mjs';
import {openNativeFixtureStorage} from '../../src/migration/storage-facade.mjs';
import {snapshotProfile} from '../../src/migration/snapshot.mjs';
import {openControllerStorage} from '../../src/controller/storage-service.mjs';
import {createWorkDocumentStore} from '../../src/work/document-store.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {verifyStageSnapshot,createStage,applyStageMigration,createFixtureProfilePointer,switchFixtureProfile} from '../../src/migration/stage.mjs';
const root=process.argv[2];
await writeFile(root+'/migration-fixture.json',JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}));
const controller=openControllerStorage({dataDir:root});controller.connection.prepare('INSERT INTO projects VALUES(?,?)').run('fixture','{"title":"original"}');
const docs=createWorkDocumentStore({rootDir:root+'/work/documents'});await docs.initialize();await docs.create({itemId:'poster',document:{...createWorkDocument('design'),id:'poster'}});
const fixtureCapability=openMigrationFixture(root),host=await openNativeFixtureStorage(fixtureCapability),barrier=createProfileQuiescence();
for(const entry of STORE_REGISTRY.filter(s=>s.required))barrier.registerOwner(entry.storeId==='work-documents'?docs.snapshotOwner:createSnapshotAdmission({storeId:entry.storeId,drain:async()=>{},inspect:()=>({childrenStopped:true,gcPaused:true,unknownWork:false})}).snapshotOwner);
const receipt=await barrier.prepareSnapshot({transactionId:'update-journal-fixture',lease:host.lease});
try{
 const manifest=await snapshotProfile({fixtureCapability,lease:host.lease,quiescence:{barrier,receipt},destination:await host.createStage()});
 const verified=await verifyStageSnapshot({manifest,fixtureCapability,lease:host.lease,quiescence:{barrier,receipt}});
 const stage=await createStage(verified),ready=await applyStageMigration(stage,{migrationId:'preserve-current-v1'}),pointer=await createFixtureProfilePointer(verified);
 await switchFixtureProfile(pointer,ready);
 console.log(JSON.stringify({source:manifest.stageDirectory,journal:stage.directory+'/journal/0001-leased.json'}));
}finally{await barrier.releaseSnapshot(receipt);await host.close();await docs.close();controller.close();}
