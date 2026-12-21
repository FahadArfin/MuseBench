// Experimental local delivery only. Never runs an installer, launches an app,
// downloads prerequisites, discovers credentials, or publishes anything.
import {lstat,readFile,readdir,mkdir,writeFile} from 'node:fs/promises';
import {execFile} from 'node:child_process';
import {promisify,isDeepStrictEqual} from 'node:util';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
import {noLinks,within,safeRelative,sha256,fingerprint,fileRecord,inventory,PINNED_RUNTIME,ENTRYPOINTS,validatePilotPackage} from '../rust-pilot-artifact.mjs';
import {assertSupplementalCoverage,selectedMissingPackagesFromCorpus} from '../rust-pilot-license-coverage.mjs';
import {validateNativeManifest,closedObject} from './manifest.mjs';
import {vendoredRustInput} from '../rust-pilot-artifact.mjs';
import {verifySigningPolicy,finalizeNativeArtifacts} from './signing.mjs';

const PROJECT=fileURLToPath(new URL('../../',import.meta.url));
const OWNED=path.join(PROJECT,'artifacts/rust-migration-continuation');
const exec=promisify(execFile), HASH=/^[a-f0-9]{64}$/;
const sorted=records=>records.sort((a,b)=>a.path<b.path?-1:a.path>b.path?1:0);
const version=value=>typeof value==='string'&&/^\d{1,5}\.\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(value)&&value.split('.').every(n=>Number(n)<=65535);
function atLeast(actual,minimum) {const a=actual.split('.').map(Number),b=minimum.split('.').map(Number);for(let i=0;i<4;i++){if(a[i]!==b[i])return a[i]>b[i];}return true;}
export function nativeInstallerConfiguration(options={}) {
 closedObject(options,[],['channel']);
 if((options.channel??'experimental')!=='experimental') throw Error('Stable installer switch is not enabled; experimental scope required.');
 return {channel:'experimental',appId:'local.musebench.native.experimental',productName:'MuseBench Native Experimental',executable:'pilot/MuseBenchPilot.exe',installDirectory:'MuseBench Native Experimental',protocols:[],fileAssociations:[]};
}
async function ownedDestination(directory) {
 if(typeof directory!=='string'||!path.isAbsolute(directory)||path.resolve(directory)!==directory||path.dirname(directory)!==path.resolve(OWNED)||!/^native-[a-f0-9-]{36}$/.test(path.basename(directory))) throw Error('A unique owned native-UUID destination under artifacts/rust-migration-continuation is required.');
 await noLinks(directory);return directory;
}
async function json(file) {await noLinks(file);const s=await lstat(file);if(!s.isFile()||s.size>16*1024*1024) throw Error('Bounded JSON file required.');return JSON.parse(await readFile(file,'utf8'));}
async function bytesMatching(root,record) {
 safeRelative(record.path);const file=path.join(root,record.path);await noLinks(file);const bytes=await readFile(file);
 if(bytes.length!==record.bytes||sha256(bytes)!==record.sha256) throw Error(`Source/dependency inventory size/hash mismatch: ${record.path}`);
 return bytes;
}
async function currentRustInputs(root) {
 const names=[];
 async function visit(directory) {
  await noLinks(directory);
  for(const item of await readdir(directory,{withFileTypes:true})) {
   const file=path.join(directory,item.name),name=path.relative(root,file).split(path.sep).join('/'),vendored=vendoredRustInput(name);
   if(['target','.git'].includes(item.name)){if(vendored)throw Error('Unsupported vendor build or metadata directory.');continue;}await noLinks(file);
   if(item.isDirectory()) await visit(file);
   else if(item.isFile()&&(vendored||/\.(rs|toml)$/.test(item.name)||item.name==='Cargo.lock')) names.push(name);
  }
 }
 await visit(path.join(root,'rust'));return names.sort();
}
export async function assertCurrentSource(build,pilot) {
 const expected=pilot.source.files.map(file=>file.path).filter(name=>name.startsWith('rust/')&&!name.startsWith('rust/target/')&&(vendoredRustInput(name)||/\.(rs|toml)$/.test(name)||name==='rust/Cargo.lock')).sort();
 if(!isDeepStrictEqual(await currentRustInputs(build.sourceRoot),expected)) throw Error('Rust source inventory membership changed after build.');
 for(const record of pilot.source.files) await bytesMatching(build.sourceRoot,record);
}
async function assertCurrentGit(build) {
 const head=(await exec('git',['rev-parse','HEAD'],{cwd:build.sourceRoot,windowsHide:true})).stdout.trim();
 const dirty=(await exec('git',['status','--porcelain','--untracked-files=normal'],{cwd:build.sourceRoot,windowsHide:true})).stdout.trim();
 if(head!==build.commit||dirty) throw Error('Current source must be the clean exact candidate commit.');
}
function validRecords(records) {
 if(!Array.isArray(records)||records.length>50000) throw Error('Invalid dependency inventory.');
 let previous='';const seen=new Set();
 for(const record of records) {closedObject(record,['path','bytes','sha256']);safeRelative(record.path);if(record.path<=previous||seen.has(record.path.toLowerCase())||!Number.isSafeInteger(record.bytes)||record.bytes<1||!HASH.test(record.sha256)) throw Error('Invalid dependency path/order/hash.');previous=record.path;seen.add(record.path.toLowerCase());}
}
/** Detect executable version from installed locations; registry declarations alone
 * cannot satisfy this prerequisite. This reads files/trust only, with no install. */
export async function detectWebView2Prerequisite({minimumVersion}={}) {
 if(!version(minimumVersion)||process.platform!=='win32') throw Error('Windows WebView2 prerequisite version required.');
 const script=`$ErrorActionPreference='Stop'; $env:PSModulePath=Join-Path $PSHOME 'Modules'; $found=@(); foreach($base in @([Environment]::GetFolderPath('ProgramFilesX86'),$env:LOCALAPPDATA)){if(!$base){continue}; $root=Join-Path $base 'Microsoft/EdgeWebView/Application'; if(!(Test-Path -LiteralPath $root)){continue}; foreach($dir in Get-ChildItem -LiteralPath $root -Directory){$p=Join-Path $dir.FullName 'msedgewebview2.exe'; if(!(Test-Path -LiteralPath $p)){continue}; $i=Get-Item -LiteralPath $p; $s=Get-AuthenticodeSignature -LiteralPath $p; if($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch '(^|, )O=Microsoft Corporation(,|$)'){continue}; $v=$i.VersionInfo.FileVersion; if($v -notmatch '^\\d+\\.\\d+\\.\\d+\\.\\d+$'){continue}; $found+=@{path=$i.FullName;version=$v;sha256=(Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLowerInvariant();verified=$true}}}; ConvertTo-Json -InputObject @($found) -Compress`;
 const {stdout}=await exec(path.join(process.env.SystemRoot??'C:/Windows','System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoLogo','-NoProfile','-NonInteractive','-Command',script],{windowsHide:true,timeout:30000,maxBuffer:128*1024});
 const found=JSON.parse(stdout.trim());
 if(!Array.isArray(found)) throw Error('Invalid WebView2 prerequisite detector output.');
 return found.filter(item=>version(item.version)&&atLeast(item.version,minimumVersion)).sort((a,b)=>atLeast(a.version,b.version)?-1:1)[0]??null;
}
function prerequisite(value,minimum) {
 if(!value) throw Error('WebView2 prerequisite missing; install separately with explicit authorization. No automatic download.');
 closedObject(value,['path','version','sha256','verified']);
 if(typeof value.path!=='string'||!value.path||!version(value.version)||!atLeast(value.version,minimum)||!HASH.test(value.sha256)||value.verified!==true) throw Error('WebView2 prerequisite executable/version verification failed.');
 return value;
}
async function completeLicenses(pilot,directory) {
 const licenses=pilot.licenses;
 if(licenses.complete===true&&Array.isArray(licenses.missingTexts)&&licenses.missingTexts.length===0) return;
 const supplemental=licenses.supplemental,selection=supplemental?.windowsSelection;
 if(supplemental?.scope!=='missing-selected-windows-metadata'||selection?.authority!=='fresh-locked-offline-cargo'||selection.target!=='x86_64-pc-windows-msvc'||selection.lockSha256!==licenses.lockSha256||!HASH.test(selection.metadataSha256)||!Array.isArray(selection.packages)||!selection.packages.length) throw Error('Cargo license gap requires independently bound complete Windows coverage.');
 async function sealedJson(name,digest,size) {
  safeRelative(name);const file=pilot.files.find(item=>item.path===name),dependency=pilot.dependencies.files.find(item=>item.path===name);
  if(!file||!isDeepStrictEqual(file,dependency)||!HASH.test(digest)||file.sha256!==digest||file.bytes>8*1024*1024||size!==undefined&&file.bytes!==size)throw Error('Supplemental sealed corpus/manifest binding mismatch.');
  return JSON.parse(await bytesMatching(directory,file));
 }
 if(supplemental.manifestPath!=='licenses/supplemental/manifest.json')throw Error('Supplemental sealed manifest path mismatch.');
 const supplement=await sealedJson(supplemental.manifestPath,supplemental.manifestSha256),binding=supplement.inventory;
 if(supplement.schemaVersion!==1||supplement.scope!==supplemental.scope||supplement.target!==selection.target||supplement.lockSha256!==licenses.lockSha256||binding?.kind!=='bound-corpus'||!Number.isSafeInteger(binding.bytes)||binding.bytes<1||binding.sha256!==supplement.corpusIndexSha256||binding.sha256!==supplemental.sourceCorpusIndexSha256)throw Error('Supplemental original corpus provenance binding mismatch.');
 safeRelative(binding.path);
 const corpus=await sealedJson('licenses/supplemental/'+binding.path,binding.sha256,binding.bytes);
 const key=pkg=>[pkg.name,pkg.version,pkg.source].join('\0');
 if(!Array.isArray(corpus.packages)||!Array.isArray(licenses.packages)||!isDeepStrictEqual(corpus.missingTexts,licenses.missingTexts)||['schemaVersion','scope','lockSha256','metadataSha256','metadataSource','resolutionAuthority'].some(field=>!isDeepStrictEqual(corpus[field],licenses[field])))throw Error('Supplemental original corpus identity/provenance mismatch.');
 const originals=new Map(corpus.packages.map(pkg=>[key(pkg),pkg])),current=new Map(licenses.packages.map(pkg=>[key(pkg),pkg]));
 if(originals.size!==corpus.packages.length||current.size!==licenses.packages.length||originals.size!==current.size)throw Error('Supplemental original corpus package membership mismatch.');
 for(const [id,pkg]of originals){
  const actual=current.get(id),{files,...identity}=pkg;
  if(!actual||!Array.isArray(files)||!Array.isArray(actual.files))throw Error('Supplemental original corpus package identity mismatch.');
  const {files:integratedFiles,...integratedIdentity}=actual;
  if(!isDeepStrictEqual(identity,integratedIdentity)||!isDeepStrictEqual(files,integratedFiles.slice(0,files.length)))throw Error('Supplemental original corpus package identity/provenance mismatch.');
 }
 const selected=selection.packages.map(item=>{const pkg=licenses.packages.find(p=>p.name===item.name&&p.version===item.version&&p.source===item.source);if(!pkg)throw Error('License selection package mismatch.');return pkg;});
 // Supplements append notices to package.files but preserve missingTexts. Only
 // the independently bound original corpus can define the original missing set.
 const expectedPackages=selectedMissingPackagesFromCorpus(corpus,{lockSha256:licenses.lockSha256,selectedPackages:selected});
 const expectedSdkComponents=selected.some(pkg=>pkg.name==='webview2-com-sys')?[{name:'Microsoft.Web.WebView2',version:'1.0.3650.58'}]:[];
 // The original all-target disclosure is preserved; this accepts only a complete
 // independently captured Windows selection, never a declared arbitrary subset.
 if(!assertSupplementalCoverage(supplement,{expectedPackages,expectedSdkComponents,scope:'missing-selected-windows-metadata'}).complete)throw Error('Unresolved Windows license gap.');
}
async function validateInputs(build,dependencyManifest,adapters) {
 closedObject(build,['directory','manifestSha256','sourceRoot','commit','version']);
 for(const key of ['directory','sourceRoot']) if(typeof build[key]!=='string'||!path.isAbsolute(build[key])||path.resolve(build[key])!==build[key]) throw Error('Canonical absolute build/source directories required.');
 if(!HASH.test(build.manifestSha256)||!/^[a-f0-9]{40}$/.test(build.commit)||!/^\d+\.\d+\.\d+$/.test(build.version)) throw Error('Exact build candidate identity required.');
 const pilot=await validatePilotPackage({directory:build.directory,expectedManifestSha256:build.manifestSha256});
 if(pilot.status!=='candidate'||pilot.source.rustBuildMatches!==true||pilot.source.gitDirty!==false||pilot.source.gitHead!==build.commit) throw Error('Clean exact-commit candidate build receipt required.');
 if((await json(path.join(build.directory,'package.json'))).version!==build.version) throw Error('Candidate version differs from the exact bundled package version.');
 if(!adapters.signatureVerifier&&!adapters.webviewDetector) await assertCurrentGit(build);
 await assertCurrentSource(build,pilot);
 const source=new Map();for(const record of pilot.source.files) source.set(record.path,await bytesMatching(build.sourceRoot,record));
 const helper=await json(path.join(build.directory,'native/bin/MuseBenchJob.build.json'));
 if(helper.source!=='native/windows-job.cs'||!source.has(helper.source)||helper.sourceSha256!==sha256(source.get(helper.source))) throw Error('Stale helper source/build receipt mismatch.');
 closedObject(dependencyManifest,['schemaVersion','files','retained','roles','webview2']);
 if(dependencyManifest.schemaVersion!==1) throw Error('Invalid dependency manifest.');
 validRecords(dependencyManifest.files);closedObject(dependencyManifest.roles,['trustedServices','editorBundle','renderWorker','electron']);closedObject(dependencyManifest.webview2,['minimumVersion']);
 if(!version(dependencyManifest.webview2.minimumVersion)) throw Error('Missing WebView2 prerequisite minimum version.');
 const extras=new Map();for(const record of dependencyManifest.files) {if(['provenance/','pilot/','build-dependencies/'].some(prefix=>record.path.startsWith(prefix))||['manifest.json','native-manifest.json','delivery-receipt.json','native-layout.json'].includes(record.path)) throw Error('Reserved dependency output.');extras.set(record.path,await bytesMatching(build.sourceRoot,record));}
 await completeLicenses(pilot,build.directory);
 return {pilot,source,extras};
}
/** buildReceipt references a validated packagePilot candidate and its exact manifest
 * hash. It never builds or invokes Cargo. Extra retained files are sourceRoot-relative
 * hash/size records; a caller-provided path or filename is never build authority. */
export async function assembleNativePackage({ownedDestination:destination,buildReceipt,dependencyManifest,channel='experimental',adapters={}}={}) {
 const configuration=nativeInstallerConfiguration({channel});await ownedDestination(destination);
 closedObject(adapters,[],['signatureVerifier','webviewDetector']);
 const input=await validateInputs(buildReceipt,dependencyManifest,adapters), {pilot,source,extras}=input;
 let snapshot=new Map();
 for(const record of pilot.files) snapshot.set(record.path,await bytesMatching(buildReceipt.directory,record));
 for(const record of pilot.dependencies.files) if(!snapshot.has(record.path)) snapshot.set(record.path,await bytesMatching(buildReceipt.sourceRoot,record));
 for(const [name,bytes] of extras) {if(snapshot.has(name)&&!snapshot.get(name).equals(bytes)) throw Error('Dependency output collision.');snapshot.set(name,bytes);source.set(name,bytes);}
 const native=snapshot.get(ENTRYPOINTS.executable);
 const helper=snapshot.get(ENTRYPOINTS.jobHelper);
 if(!native||!helper||sha256(snapshot.get('runtime/node.exe'))!==PINNED_RUNTIME.sha256||sha256(snapshot.get('runtime/LICENSE'))!==PINNED_RUNTIME.licenseSha256) throw Error('Missing exact native/helper/Node inputs.');
 for(const [role,names] of Object.entries(dependencyManifest.roles)) {
  if(!Array.isArray(names)||!names.length||names.length>50000||new Set(names).size!==names.length) throw Error(`Missing retained ${role} bundle.`);
  for(const name of names) {safeRelative(name);if(!snapshot.has(name)||!snapshot.get(name).length) throw Error(`Missing retained ${role} file.`);}
 }
 if(!dependencyManifest.roles.trustedServices.includes(ENTRYPOINTS.worker)||!dependencyManifest.roles.renderWorker.some(name=>/render-worker\.[cm]?js$/.test(name))||!dependencyManifest.roles.electron.some(name=>/(^|\/)electron\.exe$/i.test(name))) throw Error('Trusted services/render-worker/Electron entrypoints required.');
 if(dependencyManifest.retained?.find(d=>d.kind==='node')?.version!==PINNED_RUNTIME.version) throw Error('Pinned Node dependency identity required.');
 const classified=new Set((dependencyManifest.retained??[]).flatMap(item=>[...(item.files??[]),...(item.licensePaths??[])]));
 for(const name of extras.keys()) if(!classified.has(name)) throw Error(`Unclassified retained dependency/license: ${name}`);
 const webview=prerequisite(await (adapters.webviewDetector??detectWebView2Prerequisite)(dependencyManifest.webview2),dependencyManifest.webview2.minimumVersion);
 for(const name of ['package.mjs','signing.mjs','manifest.mjs']) {const file=fileURLToPath(new URL(name,import.meta.url));source.set('scripts/native-release/'+name,await readFile(file));}
 const installer=await readFile(fileURLToPath(new URL('../../native/installer/musebench-native.nsi',import.meta.url)));source.set('native/installer/musebench-native.nsi',installer);
 const sourceRecords=sorted([...source].map(([name,bytes])=>({path:name,bytes:bytes.length,sha256:sha256(bytes)})));
 const dependencyNames=new Set([...pilot.dependencies.files.map(file=>file.path),'runtime/node.exe','runtime/LICENSE',...extras.keys(),...Object.values(dependencyManifest.roles).flat()]);
 for(const dependency of dependencyManifest.retained??[]) for(const name of [...(dependency.files??[]),...(dependency.licensePaths??[])]) dependencyNames.add(name);
 const pilotNames=new Set(pilot.files.map(file=>file.path)),pilotDependencies=new Set(pilot.dependencies.files.map(file=>file.path));
 const outputName=name=>pilotNames.has(name)?'pilot/'+name:pilotDependencies.has(name)?'build-dependencies/'+name:name;
 const dependencyRecords=sorted([...dependencyNames].map(name=>{safeRelative(name);const bytes=snapshot.get(name);if(!bytes)throw Error(`Missing dependency or license: ${name}`);return {path:outputName(name),bytes:bytes.length,sha256:sha256(bytes)};}));
 const retained=dependencyManifest.retained.map(item=>({...item,files:item.files.map(outputName),licensePaths:item.licensePaths.map(outputName)}));
 const roles=Object.fromEntries(Object.entries(dependencyManifest.roles).map(([role,names])=>[role,names.map(outputName)]));
 snapshot=new Map([...snapshot].map(([name,bytes])=>[outputName(name),bytes]));
 snapshot.set('pilot/manifest.json',await readFile(path.join(buildReceipt.directory,'manifest.json')));
 snapshot.set('native-layout.json',Buffer.from(JSON.stringify({configuration,roles,pilotDirectory:'pilot',explicitMarkedFixtureArgumentsRequired:true,defaultNativeLaunchAccepted:false},null,2)+'\n'));
 const artifactRecords=sorted([...snapshot].map(([name,bytes])=>({path:name,bytes:bytes.length,sha256:sha256(bytes)})));
 const candidate={commit:buildReceipt.commit,sourceFingerprint:fingerprint(sourceRecords),artifactFingerprint:fingerprint(artifactRecords),version:buildReceipt.version,platform:'win32',arch:'x64',channel,appId:configuration.appId};
 const manifest={schemaVersion:1,purpose:'MuseBench native delivery',candidate,files:artifactRecords,source:{files:sourceRecords,fingerprint:candidate.sourceFingerprint},dependencies:{files:dependencyRecords,fingerprint:fingerprint(dependencyRecords),retained},signingPolicy:'unsigned-declared'};
 validateNativeManifest(manifest,{artifact:snapshot,source,dependencies:new Map(dependencyRecords.map(file=>[file.path,snapshot.get(file.path)]))});
 // Fail before writing for malformed inventories/prerequisites. A unique directory
 // is never replaced or recursively cleaned by production tooling, even on failure.
 await mkdir(OWNED,{recursive:true});await noLinks(OWNED);await mkdir(destination,{recursive:false});
 const packageDirectory=path.join(destination,'package');await mkdir(packageDirectory);
 for(const [name,bytes] of snapshot) {const target=path.join(packageDirectory,name);await mkdir(path.dirname(target),{recursive:true});await noLinks(target);await writeFile(target,bytes,{flag:'wx'});}
 for(const [name,bytes] of source) {const target=path.join(destination,'source',name);await mkdir(path.dirname(target),{recursive:true});await noLinks(target);await writeFile(target,bytes,{flag:'wx'});}
 await writeFile(path.join(destination,'pilot-manifest.json'),await readFile(path.join(buildReceipt.directory,'manifest.json')),{flag:'wx'});
 await writeFile(path.join(destination,'dependency-input.json'),JSON.stringify(dependencyManifest,null,2)+'\n',{flag:'wx'});
 await writeFile(path.join(destination,'installer.nsi'),installer,{flag:'wx'});
 // Vendor runtimes retain their own signatures. The unsigned policy applies to
 // MuseBench's native executable/job helper, not a false common vendor identity.
 const signing=await verifySigningPolicy({files:[path.join(packageDirectory,configuration.executable),path.join(packageDirectory,'pilot',ENTRYPOINTS.jobHelper)],policy:'unsigned-declared',verifier:adapters.signatureVerifier});
 await validatePilotPackage({directory:buildReceipt.directory,expectedManifestSha256:buildReceipt.manifestSha256});
 await assertCurrentSource(buildReceipt,pilot);
 if(!Object.keys(adapters).length) await assertCurrentGit(buildReceipt);
 for(const record of dependencyManifest.files) await bytesMatching(buildReceipt.sourceRoot,record);
 const manifestBytes=Buffer.from(JSON.stringify(manifest,null,2)+'\n');await writeFile(path.join(destination,'native-manifest.json'),manifestBytes,{flag:'wx'});
 await verifyNativePackage({ownedDestination:destination,expectedManifestSha256:sha256(manifestBytes)});
 const receipt={schemaVersion:1,purpose:'MuseBench native experimental package',scope:Object.keys(adapters).length?'fixture-orchestration':'local-windows-package',packageDirectory,configuration,manifest,manifestSha256:sha256(manifestBytes),pilotManifestSha256:buildReceipt.manifestSha256,signing,webview2:{...webview,minimumVersion:dependencyManifest.webview2.minimumVersion},sourceInputsStable:true,installerBuilt:false,publicationAvailable:false};
 await writeFile(path.join(destination,'delivery-receipt.json'),JSON.stringify(receipt,null,2)+'\n',{flag:'wx'});
 return receipt;
}
export async function verifyNativePackage({ownedDestination:destination,expectedManifestSha256}={}) {
 await ownedDestination(destination);if(!HASH.test(expectedManifestSha256)) throw Error('Exact expected native manifest hash required.');
 const file=path.join(destination,'native-manifest.json');await noLinks(file);const bytes=await readFile(file);
 if(sha256(bytes)!==expectedManifestSha256) throw Error('Native manifest hash mismatch.');
 const manifest=await json(file),artifact=new Map(),source=new Map(),dependencies=new Map();
 const directory=path.join(destination,'package'), actual=await inventory(directory);
 if(!isDeepStrictEqual(actual,manifest.files.map(file=>file.path))) throw Error('Missing or unlisted native package inventory.');
 for(const record of manifest.files) artifact.set(record.path,await bytesMatching(directory,record));
 for(const record of manifest.source.files) source.set(record.path,await bytesMatching(path.join(destination,'source'),record));
 for(const record of manifest.dependencies.files) dependencies.set(record.path,artifact.get(record.path));
 const pilotManifest=manifest.files.find(file=>file.path==='pilot/manifest.json');
 if(!pilotManifest) throw Error('Preserved pilot package manifest required.');
 await validatePilotPackage({directory:path.join(directory,'pilot'),expectedManifestSha256:pilotManifest.sha256});
 return validateNativeManifest(manifest,{artifact,source,dependencies});
}
/** Optional explicit local NSIS compiler. Never invokes its output. Compiler bytes
 * must be independently pinned by the host; the generated final receipt hashes
 * installer bytes only after any explicitly provided signing/stamping capability. */
export async function buildNativeInstaller({ownedDestination:destination,expectedManifestSha256,compiler,compilerSha256,signingPolicy='unsigned-declared',signer,verifier}={}) {
 await verifyNativePackage({ownedDestination:destination,expectedManifestSha256});
 const receipt=await json(path.join(destination,'delivery-receipt.json'));
 const manifest=await json(path.join(destination,'native-manifest.json'));
 if(receipt.scope!=='local-windows-package'||receipt.manifestSha256!==expectedManifestSha256||!isDeepStrictEqual(receipt.manifest,manifest)||receipt.packageDirectory!==path.join(destination,'package')) throw Error('Actual exact-candidate Windows package required for installer assembly.');
 const installerScript=path.join(destination,'installer.nsi'),scriptRecord=manifest.source.files.find(file=>file.path==='native/installer/musebench-native.nsi');
 if(!scriptRecord||sha256(await readFile(installerScript))!==scriptRecord.sha256) throw Error('Installer script must match the candidate source inventory.');
 await verifySigningPolicy({files:[path.join(receipt.packageDirectory,nativeInstallerConfiguration().executable),path.join(receipt.packageDirectory,'pilot',ENTRYPOINTS.jobHelper)],policy:'unsigned-declared'});
 prerequisite(await detectWebView2Prerequisite({minimumVersion:receipt.webview2.minimumVersion}),receipt.webview2.minimumVersion);
 if(typeof compiler!=='string'||!path.isAbsolute(compiler)||!HASH.test(compilerSha256)||(await fileRecord(compiler,path.basename(compiler))).sha256!==compilerSha256) throw Error('Pinned local NSIS compiler required.');
 const config=nativeInstallerConfiguration(),version=receipt.manifest.candidate.version,output=path.join(destination,`MuseBench-Native-Experimental-Setup-${version}.exe`);
 try {await lstat(output);throw Error('Installer output already exists; use a new owned candidate.');}catch(error){if(error.code!=='ENOENT')throw error;}
 const minimumVersion=receipt.webview2.minimumVersion;
 if(!/^[\w .:/\\-]+$/.test(destination)) throw Error('NSIS destination contains unsupported compiler characters.');
 const names=receipt.manifest.files.map(file=>file.path);
 if(names.some(name=>/["$]/.test(name))) throw Error('Unsupported NSIS payload filename.');
 const directories=new Set();
 for(const name of names) {let parent=path.posix.dirname(name);while(parent!=='.'){directories.add(parent);parent=path.posix.dirname(parent);}}
 const uninstall=[...names.map(name=>`Delete "$INSTDIR\\${name.replaceAll('/','\\')}"`),...[...directories].sort((a,b)=>b.length-a.length).map(name=>`RMDir "$INSTDIR\\${name.replaceAll('/','\\')}"`)];
 const uninstallFile=path.join(destination,'uninstall-payload.nsh');await writeFile(uninstallFile,uninstall.join('\n')+'\n',{flag:'wx'});
 const compilation=await exec(compiler,['/V2',`/DPAYLOAD=${receipt.packageDirectory}`,`/DOUTPUT=${output}`,`/DVERSION=${version}`,`/DMIN_WEBVIEW_VERSION=${minimumVersion}`,`/DUNINSTALL_FILES=${uninstallFile}`,installerScript],{windowsHide:true,timeout:120000,maxBuffer:4*1024*1024});
 if(/\bwarning \d+:/i.test(compilation.stdout+'\n'+compilation.stderr)) throw Error('NSIS compiler warnings require review; installer not accepted.');
 const signing=await finalizeNativeArtifacts({files:[output],policy:signingPolicy,signer,verifier});
 await verifyNativePackage({ownedDestination:destination,expectedManifestSha256});
 const installer={schemaVersion:1,purpose:'MuseBench native experimental installer',scope:signing.scope==='windows-authenticode'?'local-windows-installer':'fixture-orchestration',candidate:receipt.manifest.candidate,packageManifestSha256:expectedManifestSha256,compilerSha256,configuration:config,files:[await fileRecord(output,path.basename(output))],signing,executed:false,publicationAvailable:false};
 const bytes=Buffer.from(JSON.stringify(installer,null,2)+'\n');await writeFile(path.join(destination,'installer-manifest.json'),bytes,{flag:'wx'});
 return {...installer,manifestSha256:sha256(bytes)};
}
