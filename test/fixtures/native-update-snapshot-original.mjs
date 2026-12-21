// Uses the original registry and snapshot shape for an empty disposable profile.
import {REGISTRY_FINGERPRINT} from '../../src/migration/store-registry.mjs';
const capture=JSON.parse(process.argv[2]);
if(capture.issues.length||capture.files.length||capture.dbs.length)throw Error('Expected empty inert fixture.');
const references={workRevisions:0,workAssets:0,sourceObjects:0,codeImages:0,siteBundles:0,externalRoots:[]};
console.log(JSON.stringify({schemaVersion:1,transactionId:'update-fixture',scope:'whole-profile-fixture',registryFingerprint:REGISTRY_FINGERPRINT,sourceGeneration:capture.sourceGeneration,stageDirectory:capture.stageDirectory.replace(/^\\\\\?\\/,''),dbs:capture.dbs,assets:[],issues:[],references}));
