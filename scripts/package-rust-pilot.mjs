import {lstat,readdir,readFile,mkdir,writeFile,copyFile,rename,rm,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {createRequire,isBuiltin} from 'node:module';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {randomUUID} from 'node:crypto';
import {gunzipSync} from 'node:zlib';
import {setTimeout as delay} from 'node:timers/promises';
import {isDeepStrictEqual} from 'node:util';
import {CURRENT_OWNED_BROKER_SOURCE,PACKAGE_PURPOSE,GENERATED_BY,PINNED_RUNTIME,ENTRYPOINTS,sha256,safeRelative,within,noLinks,inventory,checkDirectories,fileRecord,fingerprint,validateManifest,validatePilotPackage,validateCompiledResources} from './rust-pilot-artifact.mjs';
import {integrateSupplementalLicenses} from './rust-pilot-supplemental.mjs';
import {artboardFontNotice,INTER_NOTICE_PATH,vendoredRustInput} from './rust-pilot-artifact.mjs';
export {validatePilotPackage} from './rust-pilot-artifact.mjs';

const PROJECT=fileURLToPath(new URL('../',import.meta.url));
const require=createRequire(import.meta.url),ts=require('typescript'),exec=promisify(execFile);
const exists=async file=>{try{await lstat(file);return true;}catch(error){if(error.code==='ENOENT')return false;throw error;}};
const ordered=files=>files.sort((a,b)=>a.path<b.path?-1:a.path>b.path?1:0);
export async function selectWindowsPackages(sourceRoot){
 const rustRoot=path.join(sourceRoot,'rust'),lockFile=path.join(rustRoot,'Cargo.lock'),lock=await readFile(lockFile),cargoHome=path.resolve(process.env.CARGO_HOME??path.join(process.env.USERPROFILE??process.env.HOME??'','.cargo')),binary=path.join(cargoHome,'bin',process.platform==='win32'?'cargo.exe':'cargo'),command=await exists(binary)?binary:'cargo';
 const {stdout}=await exec(command,['metadata','--locked','--offline','--format-version','1','--filter-platform','x86_64-pc-windows-msvc'],{cwd:rustRoot,windowsHide:true,maxBuffer:32*1024*1024,env:{...process.env,PATH:path.join(cargoHome,'bin')+path.delimiter+(process.env.PATH??'')}}),metadata=JSON.parse(stdout);
 if(sha256(lock)!==sha256(await readFile(lockFile))||path.resolve(metadata.workspace_root)!==rustRoot||!Array.isArray(metadata.packages)||!metadata.packages.length||!Array.isArray(metadata.resolve?.nodes)||!metadata.resolve.nodes.length||!Array.isArray(metadata.workspace_members)||!metadata.workspace_members.length)throw Error('Windows Cargo selection workspace/lock/graph mismatch.');
 const definitions=new Map(metadata.packages.map(pkg=>[pkg.id,pkg])),nodes=new Set(metadata.resolve.nodes.map(node=>node.id));if(nodes.size!==metadata.resolve.nodes.length||definitions.size!==metadata.packages.length||metadata.workspace_members.some(id=>!nodes.has(id)))throw Error('Windows Cargo selection membership mismatch.');
 const packages=[...nodes].map(id=>{const pkg=definitions.get(id);if(!pkg)throw Error('Windows Cargo selection package missing.');return{name:pkg.name,version:pkg.version,source:pkg.source??'workspace'};});
 return{target:'x86_64-pc-windows-msvc',authority:'fresh-locked-offline-cargo',lockSha256:sha256(lock),metadataSha256:sha256(Buffer.from(stdout)),packages};
}
function tarFileHashes(archive,prefix){
 const tar=gunzipSync(archive,{maxOutputLength:256*1024*1024}),files=new Map(),text=bytes=>bytes.subarray(0,bytes.indexOf(0)===-1?bytes.length:bytes.indexOf(0)).toString('utf8');let extendedName;
 for(let offset=0;offset+512<=tar.length;){const header=tar.subarray(offset,offset+512);if(header.every(byte=>byte===0))break;const raw=text(header.subarray(124,136)).trim();if(!/^[0-7]+$/.test(raw))throw Error('Invalid Cargo archive file size.');const size=parseInt(raw,8),name=extendedName??[text(header.subarray(345,500)),text(header.subarray(0,100))].filter(Boolean).join('/');if(size>tar.length-offset-512)throw Error('Truncated Cargo archive.');const body=tar.subarray(offset+512,offset+512+size);extendedName=undefined;
  if(header[156]===76)extendedName=text(body).replace(/\n$/,'');
  else if(header[156]===120){for(const line of body.toString('utf8').split('\n')){const match=line.match(/^\d+ path=(.*)$/);if(match)extendedName=match[1];}}
  else if((header[156]===0||header[156]===48)&&name.startsWith(prefix+'/')){const relative=name.slice(prefix.length+1);safeRelative(relative);if(files.has(relative))throw Error(`Duplicate Cargo archive path: ${prefix}/${relative}`);files.set(relative,sha256(body));}
  offset+=512+Math.ceil(size/512)*512;
 }return files;
}

export async function cargoLicenses({sourceRoot,cargoMetadataFile,resolutionProof}){
 const rustRoot=path.join(sourceRoot,'rust'),lockBytes=await readFile(path.join(rustRoot,'Cargo.lock')),lock=lockBytes.toString('utf8');
 const cargoHome=path.resolve(process.env.CARGO_HOME??path.join(process.env.USERPROFILE??process.env.HOME??'','.cargo'));
 let metadataBytes;
 if(cargoMetadataFile){if(!path.isAbsolute(cargoMetadataFile)||!within(sourceRoot,cargoMetadataFile))throw Error('Cargo metadata input must be inside source root.');await noLinks(cargoMetadataFile);metadataBytes=await readFile(cargoMetadataFile);}
 else{const binary=path.join(cargoHome,'bin',process.platform==='win32'?'cargo.exe':'cargo'),command=await exists(binary)?binary:'cargo';const result=await exec(command,['metadata','--locked','--offline','--format-version','1'],{cwd:rustRoot,windowsHide:true,maxBuffer:32*1024*1024,env:{...process.env,PATH:path.join(cargoHome,'bin')+path.delimiter+(process.env.PATH??'')}});metadataBytes=Buffer.from(result.stdout);}
 const metadata=JSON.parse(metadataBytes);if(path.resolve(metadata.workspace_root)!==rustRoot||!Array.isArray(metadata.packages)||!metadata.packages.length||!Array.isArray(metadata.resolve?.nodes)||!metadata.resolve.nodes.length||!Array.isArray(metadata.workspace_members)||!metadata.workspace_members.length||metadata.packages.length>5000)throw Error('Cargo metadata workspace or resolved graph mismatch.');
 // Supplied metadata is evidence only when independently captured by the validated build.
 // A self-consistent truncated supplied graph must not define its own completeness.
 if(cargoMetadataFile&&(resolutionProof?.schemaVersion!==1||resolutionProof.scope!=='cargo-metadata-locked-all-targets'||resolutionProof.lockSha256!==sha256(lockBytes)||resolutionProof.metadataSha256!==sha256(metadataBytes)))throw Error('Cargo metadata complete resolution proof mismatch; capture fresh locked all-target metadata in the build receipt.');
 const locked=new Map();for(const block of lock.split(/^\[\[package\]\]\s*$/m).slice(1)){const item={};for(const key of ['name','version','source','checksum']){const value=block.match(new RegExp('^'+key+' = ("(?:[^"\\\\]|\\\\.)*")\\s*$','m'));if(value)item[key]=JSON.parse(value[1]);}if(!item.name||!item.version)throw Error('Invalid Cargo locked package.');locked.set(`${item.name}\0${item.version}\0${item.source??''}`,item);}
 const resolved=new Set(metadata.resolve.nodes.map(node=>node.id)),workspace=new Set(metadata.workspace_members),definitions=new Map(metadata.packages.map(pkg=>[pkg.id,pkg])),packages=[],missingTexts=[],mapping=new Map(),records=[],bindings=new Map();
 if(resolved.size!==metadata.resolve.nodes.length||definitions.size!==metadata.packages.length||workspace.size!==metadata.workspace_members.length||workspace.size>resolved.size)throw Error('Duplicate or invalid Cargo metadata graph membership.');
 for(const id of workspace)if(!resolved.has(id)||!definitions.has(id)||definitions.get(id).source!==null)throw Error('Cargo metadata workspace member is absent from the resolved graph.');
 if(metadata.resolve.root!==null&&(!workspace.has(metadata.resolve.root)||!resolved.has(metadata.resolve.root)))throw Error('Cargo metadata root is absent from the resolved workspace.');
 for(const node of metadata.resolve.nodes){if(!definitions.has(node.id)||!Array.isArray(node.dependencies)||!Array.isArray(node.deps))throw Error('Cargo metadata resolved node/edges are incomplete.');const targets=[...new Set(node.deps.map(dep=>dep.pkg))].sort();if(node.dependencies.length!==new Set(node.dependencies).size||node.dependencies.some(id=>!resolved.has(id))||targets.some(id=>!resolved.has(id))||JSON.stringify(targets)!==JSON.stringify([...node.dependencies].sort()))throw Error('Cargo metadata dependency edge mismatch.');}
 const licenseSnapshots=[];
 const licenseName=/^(?:licen[cs]e|copying|copyright|notice|authors)(?:[._-].*|$)/i,licenseDirs=/^(?:licen[cs]es?|third[-_]party|assets|resources|fonts)$/i;
 for(const pkg of [...metadata.packages].filter(pkg=>resolved.has(pkg.id)).sort((a,b)=>(a.name+'@'+a.version+'@'+a.id).localeCompare(b.name+'@'+b.version+'@'+b.id))){
  const identity=locked.get(`${pkg.name}\0${pkg.version}\0${pkg.source??''}`);if(!identity)throw Error(`Cargo metadata does not match locked package: ${pkg.name}@${pkg.version}`);
  if(typeof pkg.manifest_path!=='string'||!path.isAbsolute(pkg.manifest_path))throw Error('Invalid Cargo package manifest path.');await noLinks(pkg.manifest_path);const packageRoot=await realpath(path.dirname(pkg.manifest_path));
  let archiveFiles;
  if(pkg.source?.startsWith('registry+')){
   const registryRoot=path.join(cargoHome,'registry/src');if(!within(registryRoot,packageRoot)||path.basename(packageRoot)!==pkg.name+'-'+pkg.version||!/^([0-9a-f]{64})$/.test(identity.checksum))throw Error('Cargo registry package root/checksum identity mismatch.');
   const registry=path.relative(registryRoot,packageRoot).split(path.sep)[0],archiveFile=path.join(cargoHome,'registry/cache',registry,pkg.name+'-'+pkg.version+'.crate');await noLinks(archiveFile);const stat=await lstat(archiveFile);if(!stat.isFile()||stat.size>128*1024*1024)throw Error('Cargo registry archive size/path rejected.');const archive=await readFile(archiveFile);if(sha256(archive)!==identity.checksum)throw Error('Cargo registry archive checksum mismatch.');archiveFiles=tarFileHashes(archive,pkg.name+'-'+pkg.version);
  }else if(pkg.source?.startsWith('git+')){if(!within(path.join(cargoHome,'git/checkouts'),packageRoot))throw Error('Cargo git package root escapes checked-out dependency cache.');}
  else if(pkg.source!==null||!within(rustRoot,packageRoot))throw Error('Cargo local package root escapes Rust workspace.');
  bindings.set([pkg.name,pkg.version,pkg.source??'workspace'].join('\0'),{packageRoot,registryManifestSha256:archiveFiles?.get('Cargo.toml'),originalManifestSha256:archiveFiles?.get('Cargo.toml.orig'),vcsMetadataSha256:archiveFiles?.get('.cargo_vcs_info.json'),changelogSha256:archiveFiles?.get('CHANGELOG.md'),staticLoaderSha256:archiveFiles?.get('x64/WebView2LoaderStatic.lib')});
  async function findCandidates(){const candidates=new Set();async function discover(directory,deep=false){await noLinks(directory);for(const entry of (await readdir(directory,{withFileTypes:true})).sort((a,b)=>a.name.localeCompare(b.name))){const file=path.join(directory,entry.name);if(entry.isSymbolicLink()){if(deep||licenseName.test(entry.name)||licenseDirs.test(entry.name))throw Error('Cargo license links/junctions are forbidden.');continue;}if(entry.isFile()&&(licenseName.test(entry.name)||deep&&/licen[cs]es?/i.test(path.relative(packageRoot,directory))))candidates.add(file);else if(entry.isDirectory()&&(deep||licenseDirs.test(entry.name)))await discover(file,true);}}await discover(packageRoot);
   if(pkg.license_file){if(typeof pkg.license_file!=='string'||path.isAbsolute(pkg.license_file))throw Error('Cargo license file path must be relative to package root.');safeRelative(pkg.license_file.split(path.sep).join('/'));const file=path.resolve(packageRoot,pkg.license_file);if(!within(packageRoot,file))throw Error('Cargo license file escapes package root.');await noLinks(file);candidates.add(file);}return[...candidates].sort();}
  const discovered=await findCandidates(),candidates=new Set(discovered);licenseSnapshots.push({findCandidates,paths:discovered});
  const repositoryFallback=!candidates.size&&workspace.has(pkg.id)&&pkg.license==='MIT';if(repositoryFallback)candidates.add(path.join(sourceRoot,'LICENSE'));
  const id=safeRelative(`${pkg.name}-${pkg.version}-${sha256(pkg.source??pkg.id).slice(0,12)}`),files=[];
  for(const file of [...candidates].sort()){
   const relative=repositoryFallback?'LICENSE':path.relative(packageRoot,file).split(path.sep).join('/');safeRelative(relative);const output=`licenses/cargo/${id}/${relative}`,record=await fileRecord(file,output);if(record.bytes>5*1024*1024)throw Error('Cargo license/notice file exceeds bounded size.');
   if(archiveFiles&&archiveFiles.get(relative)!==record.sha256)throw Error(`Cargo license file archive checksum mismatch: ${pkg.name}/${relative}`);
   mapping.set(output,file);records.push(record);files.push({path:output,sourcePath:repositoryFallback?'repository/LICENSE':relative,bytes:record.bytes,sha256:record.sha256});
  }
  const entry={name:pkg.name,version:pkg.version,source:pkg.source??'workspace',checksum:identity.checksum??null,declaredLicense:pkg.license??null,repositoryLicenseFallback:repositoryFallback,files};packages.push(entry);if(!files.length)missingTexts.push({name:entry.name,version:entry.version,source:entry.source,declaredLicense:entry.declaredLicense,reason:'No license or notice text found in declared license_file or conventional package license/assets/resources/fonts paths.'});
 }
 if(packages.length!==resolved.size)throw Error('Cargo metadata resolved nodes missing package definitions.');
 return{mapping,records,bindings,async assertStable(){for(const snapshot of licenseSnapshots)if(JSON.stringify(await snapshot.findCandidates())!==JSON.stringify(snapshot.paths))throw Error('Cargo license source inventory membership changed during package assembly.');},manifest:{schemaVersion:1,scope:'all-target-resolved-metadata',complete:missingTexts.length===0,lockSha256:sha256(lockBytes),metadataSha256:sha256(metadataBytes),metadataSource:cargoMetadataFile?{path:path.relative(sourceRoot,cargoMetadataFile).split(path.sep).join('/'),bytes:metadataBytes.length,sha256:sha256(metadataBytes)}:null,resolutionAuthority:cargoMetadataFile?'validated-build-receipt':'fresh-locked-offline-cargo',collection:'Declared license_file, package license/notice files and conventional license/assets/resources/fonts directories; missing texts are explicit.',packages,missingTexts}};
}

export async function rustInputRecords(sourceRoot){
 const records=[];
 async function visit(directory){await noLinks(directory);for(const entry of await readdir(directory,{withFileTypes:true})){
  const file=path.join(directory,entry.name),name=path.relative(sourceRoot,file).split(path.sep).join('/'),vendored=vendoredRustInput(name);
  if(['target','.git'].includes(entry.name)){if(vendored)throw Error('Unsupported vendor build or metadata directory.');continue;}await noLinks(file);
  if(entry.isDirectory())await visit(file);else if(vendored||/\.(rs|toml)$/.test(entry.name)||entry.name==='Cargo.lock')records.push(await fileRecord(file,name));
 }}await visit(path.join(sourceRoot,'rust'));return ordered(records);
}

/** Assemble an opt-in, fixture-only portable pilot. Never builds, installs or launches a GUI. */
export async function packagePilot({destination,sourceRoot=PROJECT,runtimeDirectory,buildReceipt,cargoMetadataFile,supplementalLicenseDirectory,ownedBrokerReceipt,ownedSpeechReceipt,preliminary=false,continuation=false}={}){
 if(!path.isAbsolute(sourceRoot))throw Error('Absolute source root required.');sourceRoot=path.resolve(sourceRoot);await noLinks(sourceRoot);if(await realpath(sourceRoot)!==sourceRoot)throw Error('Canonical source root required.');
 const allowed=path.join(sourceRoot,'artifacts/rust-migration/package');destination??=allowed;
 if(continuation!==false&&continuation!==true)throw Error('Explicit boolean continuation mode required.');
 if(continuation){if(!path.isAbsolute(destination)||path.resolve(destination)!==destination||path.dirname(destination)!==path.join(sourceRoot,'artifacts/rust-migration-continuation')||!/^pilot-[a-f0-9-]{36}$/.test(path.basename(destination)))throw Error('Isolated continuation pilot destination required.');if(preliminary)throw Error('Continuation assembly requires an exact candidate, not preliminary source.');}
 else if(!path.isAbsolute(destination)||path.resolve(destination)!==allowed)throw Error('Destination must be the owned artifacts/rust-migration/package directory.');
 await noLinks(destination);
 // Ownership authorizes replacement only for a generated package with a structurally safe file list.
 // Reject added files and links, while allowing repair of corrupted/missing generated bytes.
 async function checkReplacement(){if(await exists(destination)){
  if(continuation)throw Error('Continuation destination already exists; replacement is forbidden.');
  const marker=path.join(destination,'manifest.json');await noLinks(marker);let old;try{old=JSON.parse(await readFile(marker,'utf8'));}catch{throw Error('Refusing to replace a destination without an owned generated package manifest.');}
  try{validateManifest(old,{allowLegacyBuildIdentity:true});}catch{throw Error('Refusing to replace an unowned or invalid generated package destination.');}
  const owned=new Set(['manifest.json',...old.files.map(file=>safeRelative(file.path))]);
  await checkDirectories(destination,old.files);
  for(const file of await inventory(destination))if(!owned.has(file))throw Error('Refusing to replace a package containing unrelated files.');
 }}
 await checkReplacement();
 let continuationInputs,continuationCommit,assertContinuationGit;
 if(continuation){const collector=await import('./native-release/continuation.mjs');assertContinuationGit=collector.assertCleanContinuationSource;continuationCommit=await assertContinuationGit(sourceRoot);continuationInputs=await collector.collectContinuationInputs({sourceRoot,ownedBrokerReceipt});}
 runtimeDirectory??=path.join(sourceRoot,'artifacts/rust-migration/runtime-download');if(!path.isAbsolute(runtimeDirectory))throw Error('Absolute runtime directory required.');await noLinks(runtimeDirectory);
 for(const [name,expected]of [['node.exe',PINNED_RUNTIME.sha256],['LICENSE',PINNED_RUNTIME.licenseSha256]]){const record=await fileRecord(path.join(runtimeDirectory,name),`runtime/${name}`);if(record.sha256!==expected)throw Error(`Exact Node runtime hash mismatch: ${name}`);}
 const mapping=new Map(),sourceFiles=new Map(),depFiles=new Map(),modules=[],packages=new Set(),treeSnapshots=new Map();
 async function add(file,output,{dependency=false,scan=true}={}){
  safeRelative(output);file=path.resolve(file);if(!within(sourceRoot,file))throw Error('Package source import escapes source root.');await noLinks(file);const stat=await lstat(file);
  if(stat.isDirectory()){if(![...treeSnapshots.keys()].some(root=>within(root,file)))treeSnapshots.set(file,await inventory(file));for(const name of (await readdir(file)).sort())await add(path.join(file,name),output+'/'+name,{dependency,scan});return;}
  if(!stat.isFile())throw Error('Package source must be a regular file.');
  if(mapping.has(output)){if(mapping.get(output)!==file)throw Error('Package output collision.');return;}
  if([...mapping.keys()].some(name=>name.toLowerCase()===output.toLowerCase()))throw Error('Case-insensitive package output collision.');
  mapping.set(output,file);const relative=path.relative(sourceRoot,file).split(path.sep).join('/'),record=await fileRecord(file,relative);(dependency?depFiles:sourceFiles).set(relative,record);
  if(scan&&!dependency&&/\.[cm]?js$/.test(file))modules.push(file);
 }
 async function addPackage(specifier,from){
  const parts=specifier.split('/'),name=specifier.startsWith('@')?parts.slice(0,2).join('/'):parts[0];if(!name||name.startsWith('.')||specifier.includes('\\'))throw Error('Unsafe external package import.');
  let cursor=path.dirname(from),directory;
  while(within(sourceRoot,cursor)){const candidate=path.join(cursor,'node_modules',name);if(await exists(path.join(candidate,'package.json'))){directory=candidate;break;}if(cursor===sourceRoot)break;cursor=path.dirname(cursor);}
  if(!directory)throw Error(`Missing portable package dependency: ${name}`);await noLinks(directory);if(packages.has(directory))return;packages.add(directory);
  const json=JSON.parse(await readFile(path.join(directory,'package.json'),'utf8'));const output=path.relative(sourceRoot,directory).split(path.sep).join('/');
  await add(directory,output,{dependency:true});
  for(const dependency of Object.keys(json.dependencies??{}))await addPackage(dependency,path.join(directory,'package.json'));
  for(const dependency of Object.keys(json.optionalDependencies??{})){try{await addPackage(dependency,path.join(directory,'package.json'));}catch(error){if(!/Missing portable package dependency/.test(error.message))throw error;}}
 }
 // TypeScript is a build-time parser only. The distributed validator uses builtins only.
 async function scan(file){
  const text=await readFile(file,'utf8'),tree=ts.createSourceFile(file,text,ts.ScriptTarget.Latest,true,ts.ScriptKind.JS),imports=[],resources=[];
  function visit(node){
   if((ts.isImportDeclaration(node)||ts.isExportDeclaration(node))&&node.moduleSpecifier&&ts.isStringLiteralLike(node.moduleSpecifier))imports.push(node.moduleSpecifier.text);
   if(ts.isCallExpression(node)&&(node.expression.kind===ts.SyntaxKind.ImportKeyword||ts.isIdentifier(node.expression)&&node.expression.text==='require')&&node.arguments.length===1&&ts.isStringLiteralLike(node.arguments[0]))imports.push(node.arguments[0].text);
   if(ts.isNewExpression(node)&&ts.isIdentifier(node.expression)&&node.expression.text==='URL'&&node.arguments?.length===2&&ts.isStringLiteralLike(node.arguments[0])&&node.arguments[1].getText(tree)==='import.meta.url')resources.push(node.arguments[0].text);
   ts.forEachChild(node,visit);
  }visit(tree);
  for(const specifier of imports){
   if(isBuiltin(specifier))continue;
   if(specifier.startsWith('.')){const target=path.resolve(path.dirname(file),specifier);await add(target,path.relative(sourceRoot,target).split(path.sep).join('/'));}
   else if(/^[a-z][a-z\d+.-]*:|^[\\/]/i.test(specifier))throw Error('Absolute/external URL imports are not portable.');
   else await addPackage(specifier,file);
  }
  for(const resource of resources){if(!resource.startsWith('.'))throw Error('Absolute resource URL is not portable.');const target=path.resolve(path.dirname(file),resource);await add(target,path.relative(sourceRoot,target).split(path.sep).join('/'));}
 }
 if(continuationInputs){
  for(const record of continuationInputs.files)await add(path.join(sourceRoot,record.sourcePath??record.path),record.path,{dependency:record.path.startsWith('node_modules/'),scan:false});
  const generated=path.join(sourceRoot,'artifacts/rust-migration-continuation','inputs-'+randomUUID());await noLinks(generated);await mkdir(generated,{recursive:true});const config=path.join(generated,'native-runtime.json');await writeFile(config,JSON.stringify(continuationInputs.runtimeConfig,null,2)+'\n',{flag:'wx'});await add(config,'native-runtime.json',{scan:false});
 }
 await add(path.join(sourceRoot,ENTRYPOINTS.worker),ENTRYPOINTS.worker);
 // Include the closed, dormant ordinary source and post-auth channel in the
 // sealed inventory; this does not register or launch an ordinary worker.
 for(const name of ['src/compat/native-code-host.mjs','src/compat/native-ordinary-code-channel.mjs','src/compat/native-ordinary-code-worker.mjs','src/compat/native-work-rehome-worker.mjs'])await add(path.join(sourceRoot,name),name);
 // Seal the fixed V3 Work writer/readback entry and its scanned source closure.
 // This adds no runtime launch or preparation authority.
 await add(path.join(sourceRoot,'scripts/rust-continuation-source-prepare-v3.mjs'),'scripts/rust-continuation-source-prepare-v3.mjs');
 await add(path.join(sourceRoot,'src/compat/continuation-finance-preparer-v3.mjs'),'src/compat/continuation-finance-preparer-v3.mjs');
 for(const name of ['templates','LICENSE','LICENSE-SCOPE.md','package.json'])await add(path.join(sourceRoot,name),name);
 if(!ownedBrokerReceipt){
  for(const name of ['native/bin/MuseBenchJob.exe','native/bin/MuseBenchJob.build.json'])await add(path.join(sourceRoot,name),name);
  const helper=JSON.parse(await readFile(path.join(sourceRoot,'native/bin/MuseBenchJob.build.json'),'utf8'));
  if(helper.schemaVersion!==1||helper.source!=='native/windows-job.cs')throw Error('Native helper receipt schema mismatch.');
  const helperExe=await fileRecord(path.join(sourceRoot,ENTRYPOINTS.jobHelper),ENTRYPOINTS.jobHelper),helperSource=await fileRecord(path.join(sourceRoot,'native/windows-job.cs'),'native/windows-job.cs');
  if(helper.exeSha256!==helperExe.sha256||helper.sourceSha256!==helperSource.sha256)throw Error('Native helper hash/build receipt mismatch.');
  sourceFiles.set(helperSource.path,helperSource);
 }
 let ownedMeasurementBroker;
 if(ownedBrokerReceipt){
  if(!path.isAbsolute(ownedBrokerReceipt)||sourceRoot!==path.resolve(PROJECT))throw Error('Owned broker receipt requires this exact source checkout.');
  await noLinks(ownedBrokerReceipt);const receiptBytes=await readFile(ownedBrokerReceipt);if(receiptBytes.length>65536)throw Error('Owned broker receipt exceeds budget.');
  const receipt=JSON.parse(receiptBytes);const {verifyOwnedBrokerFixture}=await import('./build-owned-broker-fixture.mjs');
  await verifyOwnedBrokerFixture(receipt);
  if(ownedBrokerReceipt!==path.join(receipt.directory,'build.json'))throw Error('Exact owned broker receipt path required.');
  const expectedSource=CURRENT_OWNED_BROKER_SOURCE;
  if(receipt.sourceSha256!==expectedSource)throw Error('Owned measurement broker source identity mismatch.');
  mapping.set(ENTRYPOINTS.jobHelper,receipt.executable);mapping.set('native/bin/MuseBenchJob.build.json',ownedBrokerReceipt);
  for(const file of [receipt.executable,ownedBrokerReceipt]){const relative=path.relative(sourceRoot,file).split(path.sep).join('/');safeRelative(relative);sourceFiles.set(relative,await fileRecord(file,relative));}
  const brokerSource=await fileRecord(path.join(sourceRoot,'native/windows-job-owned-broker.cs'),'native/windows-job-owned-broker.cs');
  if(brokerSource.sha256!==expectedSource)throw Error('Owned broker source changed.');
  sourceFiles.set(brokerSource.path,brokerSource);
  ownedMeasurementBroker={kind:'owned-measurement-broker-v1',sourceSha256:receipt.sourceSha256,exeSha256:receipt.exeSha256,receiptSha256:sha256(receiptBytes)};
 }
 let ownedSpeechHelper;
 if(ownedSpeechReceipt){
  if(!path.isAbsolute(ownedSpeechReceipt)||sourceRoot!==path.resolve(PROJECT))throw Error('Owned speech receipt requires this exact source checkout.');
  await noLinks(ownedSpeechReceipt);const bytes=await readFile(ownedSpeechReceipt);if(bytes.length>65536)throw Error('Owned speech receipt exceeds budget.');
  const {verifyOwnedSpeechFixture}=await import('./build-owned-speech-fixture.mjs');const receipt=await verifyOwnedSpeechFixture(JSON.parse(bytes),{receiptFile:ownedSpeechReceipt});
  if(ownedSpeechReceipt!==path.join(receipt.directory,'build.json'))throw Error('Exact owned speech receipt path required.');
  mapping.set('native/bin/MuseBenchSpeech.exe',receipt.executable);mapping.set('native/bin/MuseBenchSpeech.build.json',ownedSpeechReceipt);
  for(const file of [receipt.executable,ownedSpeechReceipt]){const relative=path.relative(sourceRoot,file).split(path.sep).join('/');safeRelative(relative);sourceFiles.set(relative,await fileRecord(file,relative));}
  const source=await fileRecord(path.join(sourceRoot,'native/windows-speech.cs'),'native/windows-speech.cs');if(source.sha256!==receipt.sourceSha256)throw Error('Speech source changed.');sourceFiles.set(source.path,source);
  if(receipt.rebindReceipt)await add(receipt.rebindReceipt,'provenance/speech-rebind.json',{scan:false});
  ownedSpeechHelper={kind:'owned-speech-helper-v1',sourceSha256:receipt.sourceSha256,exeSha256:receipt.exeSha256,receiptSha256:sha256(bytes),compilerSha256:receipt.compiler.sha256,assemblySha256:receipt.assembly.sha256};
 }
 for(let index=0;index<modules.length;index++)await scan(modules[index]);
 await add(path.join(sourceRoot,'rust/target/release/MuseBenchPilot.exe'),ENTRYPOINTS.executable,{scan:false});
 const finalReceipt=path.join(sourceRoot,'artifacts/rust-migration/pilot-build-receipt.json'),receiptFile=buildReceipt??(await exists(finalReceipt)?finalReceipt:path.join(sourceRoot,'artifacts/rust-migration/task2-build-receipt.json'));if(!path.isAbsolute(receiptFile)||!within(sourceRoot,receiptFile))throw Error('Rust build receipt must be within source root.');await noLinks(receiptFile);
 const receiptBytes=await readFile(receiptFile);if(receiptBytes.length>48*1024*1024)throw Error('Rust build receipt size exceeds budget.');const receipt=JSON.parse(receiptBytes);if(receipt.schemaVersion!==1||!Array.isArray(receipt.files)||!receipt.files.length||receipt.files.length>50000||receipt.executable?.path!=='rust/target/release/MuseBenchPilot.exe')throw Error('Invalid Rust build receipt.');
 let rustBuildMatches=receipt.sourceInputsStable===true,receiptEntries=new Set();
 for(const input of receipt.files){safeRelative(input.path);const name='rust/'+input.path;if(receiptEntries.has(name))throw Error('Duplicate Rust build receipt path.');receiptEntries.add(name);const record=await fileRecord(path.join(sourceRoot,name),name);sourceFiles.set(name,record);if(record.sha256!==input.sha256)rustBuildMatches=false;}
 // New Rust inputs cannot hide behind an old receipt. Test files also bind build provenance.
 const rustSnapshot=await rustInputRecords(sourceRoot);for(const record of rustSnapshot){if(!receiptEntries.has(record.path)||sourceFiles.get(record.path)?.sha256!==record.sha256)rustBuildMatches=false;sourceFiles.set(record.path,record);}
 let compiledResources,collectCompiledResources;
 if(continuation||receipt.compiledResources){
  ({collectRustCompiledResources:collectCompiledResources}=await import('./native-release/continuation.mjs'));
  compiledResources=await collectCompiledResources({sourceRoot,generated:receipt.compiledResources?.generated});
  validateCompiledResources(receipt.compiledResources,[...rustSnapshot,...compiledResources.files,...(compiledResources.generated?.records??[])]);
  if(!isDeepStrictEqual(receipt.compiledResources,compiledResources))throw Error('Compiled resource source/build receipt changed.');
  for(const record of [...compiledResources.files,...(compiledResources.generated?.records??[])])sourceFiles.set(record.path,record);
  const fontNotice=artboardFontNotice(compiledResources.files);
  if(fontNotice){
   mapping.set(INTER_NOTICE_PATH,path.join(sourceRoot,fontNotice.path));
   depFiles.set(INTER_NOTICE_PATH,{...fontNotice,path:INTER_NOTICE_PATH});
  }
 }
 if(receipt.executable.sha256!==(await fileRecord(path.join(sourceRoot,receipt.executable.path),receipt.executable.path)).sha256)rustBuildMatches=false;
 if(!rustBuildMatches&&!preliminary)throw Error('Rust build receipt is stale or source/executable changed; rebuild exact candidate or explicitly label preliminary.');
 const lock=await fileRecord(path.join(sourceRoot,'package-lock.json'),'package-lock.json');depFiles.set(lock.path,lock);
 for(const name of ['Cargo.lock','Cargo.toml','rust-toolchain.toml']){const record=await fileRecord(path.join(sourceRoot,'rust',name),'rust/'+name);depFiles.set(record.path,record);}
 const buildIdentity=await fileRecord(receiptFile,path.relative(sourceRoot,receiptFile).split(path.sep).join('/'));sourceFiles.set(buildIdentity.path,buildIdentity);
 mapping.set('provenance/rust-build.json',receiptFile);
 const licenses=await cargoLicenses({sourceRoot,cargoMetadataFile,resolutionProof:receipt.cargoResolution});for(const [output,file]of licenses.mapping)mapping.set(output,file);for(const record of licenses.records)depFiles.set(record.path,record);
 const supplemental=await integrateSupplementalLicenses({sourceRoot,directory:supplementalLicenseDirectory,licenses:licenses.manifest,bindings:licenses.bindings,selectWindowsPackages:()=>selectWindowsPackages(sourceRoot)});if(supplemental){for(const [output,file]of supplemental.mapping){if(mapping.has(output))throw Error('Supplemental license output collision.');mapping.set(output,file);}for(const record of supplemental.records)depFiles.set(record.path,record);sourceFiles.set(supplemental.sourceRecord.path,supplemental.sourceRecord);}
 if(cargoMetadataFile){const record=await fileRecord(cargoMetadataFile,path.relative(sourceRoot,cargoMetadataFile).split(path.sep).join('/'));sourceFiles.set(record.path,record);}
 const validator=fileURLToPath(new URL('./rust-pilot-artifact.mjs',import.meta.url));await noLinks(validator);mapping.set(ENTRYPOINTS.validator,validator);
 // Bind packaging implementation too; changing packaging logic changes source identity.
 const implementationFiles=new Map([fileURLToPath(import.meta.url),validator,fileURLToPath(new URL('./rust-pilot-supplemental.mjs',import.meta.url)),fileURLToPath(new URL('./rust-pilot-license-coverage.mjs',import.meta.url))].map(file=>['scripts/'+path.basename(file),file]));if(continuationInputs)implementationFiles.set('scripts/native-release/continuation.mjs',fileURLToPath(new URL('./native-release/continuation.mjs',import.meta.url)));for(const [name,file]of implementationFiles)sourceFiles.set(name,await fileRecord(file,name));
 let gitHead=null,gitDirty=null;try{gitHead=(await exec('git',['rev-parse','HEAD'],{cwd:sourceRoot})).stdout.trim();gitDirty=Boolean((await exec('git',['status','--porcelain','--untracked-files=no'],{cwd:sourceRoot})).stdout.trim());}catch{}
 if(continuation)await mkdir(path.dirname(destination),{recursive:true});
 for(const reserved of ['runtime/node.exe','runtime/LICENSE'])if([...mapping.keys()].some(name=>name.toLowerCase()===reserved.toLowerCase()||name.toLowerCase().startsWith(reserved.toLowerCase()+'/')))throw Error('Reserved runtime output collision: '+reserved);
 const stage=destination+'.staging-'+randomUUID();await noLinks(stage);await mkdir(stage,{recursive:false});
 try{
  for(const [output,file]of mapping){const target=path.join(stage,output);await mkdir(path.dirname(target),{recursive:true});await noLinks(file);await copyFile(file,target);}
  await noLinks(path.join(stage,'runtime'));await mkdir(path.join(stage,'runtime'),{recursive:true});await copyFile(path.join(runtimeDirectory,'node.exe'),path.join(stage,'runtime/node.exe'));await copyFile(path.join(runtimeDirectory,'LICENSE'),path.join(stage,'runtime/LICENSE'));
  await mkdir(path.join(stage,'licenses/cargo'),{recursive:true});await writeFile(path.join(stage,'licenses/cargo/manifest.json'),JSON.stringify(licenses.manifest,null,2)+'\n');
  const files=[];for(const name of await inventory(stage))files.push(await fileRecord(path.join(stage,name),name));
  const source=ordered([...sourceFiles.values()]),dependencies=ordered([...depFiles.values()]);
  const manifest={...(ownedMeasurementBroker?{ownedMeasurementBroker}:{}),...(ownedSpeechHelper?{ownedSpeechHelper}:{}),schemaVersion:1,purpose:PACKAGE_PURPOSE,generatedBy:GENERATED_BY,status:preliminary?'preliminary':'candidate',entrypoints:{...ENTRYPOINTS},runtime:{...PINNED_RUNTIME},buildIdentity:{receiptPath:'provenance/rust-build.json',receiptSha256:buildIdentity.sha256},source:{gitHead,gitDirty,rustBuildMatches,buildReceipt:buildIdentity.path,fingerprint:fingerprint(source),files:source},dependencies:{fingerprint:fingerprint(dependencies),files:dependencies},licenses:licenses.manifest,artifactFingerprint:fingerprint(files),files};
  await writeFile(path.join(stage,'manifest.json'),JSON.stringify(manifest,null,2)+'\n');await validatePilotPackage({directory:stage});
  // Re-enumerate membership as well as bytes after validating the staged payload,
  // immediately before publication, so additions cannot hide behind an old path set.
  for(const [output,file]of mapping){const expected=files.find(record=>record.path===output),current=await fileRecord(file,output);if(current.sha256!==expected.sha256)throw Error(`Source input changed during package assembly: ${output}`);}
  for(const record of [...source,...dependencies]){const file=mapping.get(record.path)??implementationFiles.get(record.path)??path.join(sourceRoot,record.path);const current=await fileRecord(file,record.path);if(current.sha256!==record.sha256)throw Error(`Source input changed during package assembly: ${record.path}`);}
  if(fingerprint(await rustInputRecords(sourceRoot))!==fingerprint(rustSnapshot))throw Error('Rust source inventory membership/bytes changed during package assembly.');
  if(compiledResources&&!isDeepStrictEqual(await collectCompiledResources({sourceRoot,generated:compiledResources.generated}),compiledResources))throw Error('Compiled resource membership/bytes changed during package assembly.');
  for(const [root,paths]of treeSnapshots)if(JSON.stringify(await inventory(root))!==JSON.stringify(paths))throw Error('Source directory inventory membership changed during package assembly.');
  await licenses.assertStable();
  if(continuationInputs){await continuationInputs.assertStable();await assertContinuationGit(sourceRoot,continuationCommit);}
  await noLinks(destination);await checkReplacement();let previous;
  if(await exists(destination)){previous=destination+'.previous-'+randomUUID();await rename(destination,previous);}
  try {
   for (let attempt = 0; ; attempt++) {
    try {
     await rename(stage, destination);
     break;
    } catch (error) {
     // Windows can hold the freshly scanned staging tree briefly after validation.
     if (process.platform !== 'win32' || error.code !== 'EBUSY' || attempt >= 18 || await exists(destination)) throw error;
     await delay(Math.min(2000,125 * 2 ** attempt));
    }
   }
  } catch (error) {
   if (previous) await rename(previous, destination);
   throw error;
  }
  if(previous){await noLinks(previous);if(!within(path.dirname(destination),previous)||!path.basename(previous).startsWith('package.previous-'))throw Error('Unsafe generated replacement cleanup path.');await rm(previous,{recursive:true});}
  return manifest;
 }catch(error){await noLinks(stage);if(within(path.dirname(destination),stage)&&path.basename(stage).startsWith(path.basename(destination)+'.staging-'))await rm(stage,{recursive:true,force:true});throw error;}
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href){
 const args=process.argv.slice(2),options={};
 for(let index=0;index<args.length;index++){if(args[index]==='--preliminary')options.preliminary=true;else if(['--destination','--build-receipt','--cargo-metadata','--supplemental-licenses','--owned-broker-receipt','--owned-speech-receipt'].includes(args[index])&&args[index+1]){const key={'--destination':'destination','--build-receipt':'buildReceipt','--cargo-metadata':'cargoMetadataFile','--supplemental-licenses':'supplementalLicenseDirectory','--owned-broker-receipt':'ownedBrokerReceipt','--owned-speech-receipt':'ownedSpeechReceipt'}[args[index]];options[key]=args[++index];}else throw Error('Usage: node package-rust-pilot.mjs [--preliminary] [--destination <absolute>] [--build-receipt <absolute>] [--cargo-metadata <absolute>] [--supplemental-licenses <absolute>] [--owned-broker-receipt <absolute>]');}
 try{const result=await packagePilot(options);process.stdout.write(JSON.stringify({status:result.status,artifactFingerprint:result.artifactFingerprint,sourceFingerprint:result.source.fingerprint,dependencyFingerprint:result.dependencies.fingerprint,files:result.files.length})+'\n');}catch(error){process.stderr.write(`Pilot packaging rejected: ${error.message}\n`);process.exitCode=1;}
}
