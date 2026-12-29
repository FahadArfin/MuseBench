// Explicit disposable source snapshot; no process launch or owner admission.
import {copyFile,mkdir,readFile,writeFile,realpath} from 'node:fs/promises';
import {constants} from 'node:fs';
import {randomUUID} from 'node:crypto';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {collectModuleGraph} from './native-release/continuation.mjs';
import {noLinks,inventory,fileRecord,fingerprint,safeRelative} from './rust-pilot-artifact.mjs';
const repo=path.resolve(fileURLToPath(new URL('../',import.meta.url))), parent=path.join(repo,'artifacts/rust-migration-continuation');
const entry='src/compat/rust-host.mjs', receiptName='source-fixture.json';
async function graph(){await noLinks(repo);if(await realpath(repo)!==repo)throw Error('Canonical source root required');return collectModuleGraph({sourceRoot:repo,entries:[entry],localComparisonOnly:true});}
function directoryCheck(directory){if(typeof directory!=='string'||path.dirname(directory)!==parent||!/^measurement-source-[0-9a-f-]{36}$/.test(path.basename(directory)))throw Error('Invalid fixture directory');}
export async function prepareMeasurementSourceFixture(){
 const selected=await graph();await noLinks(parent);await mkdir(parent,{recursive:true});const directory=path.join(parent,'measurement-source-'+randomUUID());await mkdir(directory);
 for(const item of selected.files){safeRelative(item.path);const from=path.join(repo,item.path),to=path.join(directory,item.path);await noLinks(from);await mkdir(path.dirname(to),{recursive:true});await copyFile(from,to,constants.COPYFILE_EXCL);const record=await fileRecord(to,item.path);if(record.bytes!==item.bytes||record.sha256!==item.sha256)throw Error('Snapshot copy changed');}
 await selected.assertStable();const receipt={schemaVersion:1,purpose:'measurement-source-fixture',directory,files:selected.files,fingerprint:fingerprint(selected.files)};
 await writeFile(path.join(directory,receiptName),JSON.stringify(receipt,null,2)+'\n',{flag:'wx'});return receipt;
}
export async function verifyMeasurementSourceFixture(receipt){
 if(!receipt||receipt.schemaVersion!==1||receipt.purpose!=='measurement-source-fixture'||!Array.isArray(receipt.files))throw Error('Invalid source fixture receipt');directoryCheck(receipt.directory);await noLinks(receipt.directory);
 const disk=JSON.parse(await readFile(path.join(receipt.directory,receiptName),'utf8'));if(JSON.stringify(disk)!==JSON.stringify(receipt))throw Error('Source fixture receipt mismatch');
 const names=await inventory(receipt.directory), expected=[...receipt.files.map(f=>safeRelative(f.path)),receiptName].sort();if(JSON.stringify(names.sort())!==JSON.stringify(expected))throw Error('Unexpected source snapshot inventory');
 const selected=await graph();if(JSON.stringify(receipt.files)!==JSON.stringify(selected.files)||receipt.fingerprint!==fingerprint(selected.files))throw Error('Source graph changed');
 for(const item of selected.files){const actual=await fileRecord(path.join(receipt.directory,item.path),item.path);if(actual.bytes!==item.bytes||actual.sha256!==item.sha256)throw Error('Snapshot bytes changed');}
 await selected.assertStable();const finalDisk=JSON.parse(await readFile(path.join(receipt.directory,receiptName),'utf8'));if(JSON.stringify(finalDisk)!==JSON.stringify(receipt))throw Error('Source fixture receipt changed');return receipt;
}
