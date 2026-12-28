// Root-only, explicit final build capture. Never run while source/Cargo owners
// are active. Output must be a new directory inside continuation artifacts.
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {execFile} from 'node:child_process';
import {promisify,isDeepStrictEqual} from 'node:util';
import {randomUUID} from 'node:crypto';
import {assertCleanContinuationSource,captureRustSourceInputs,collectRustCompiledResources,collectGpuiShaderOutput,assertStableRustSourceInputs,assertNoCompilerSelectionOverrides,planPinnedCargoBuild} from './native-release/continuation.mjs';
import {fileRecord,noLinks,fingerprint,sha256} from './rust-pilot-artifact.mjs';
const PROJECT=fileURLToPath(new URL('../',import.meta.url)),exec=promisify(execFile);
const json=value=>JSON.stringify(value,null,2)+'\n';
const envKeys=['RUSTFLAGS','RUSTDOCFLAGS','CARGO_BUILD_TARGET','CARGO_TARGET_DIR','CARGO_ENCODED_RUSTFLAGS','RUSTC','CARGO_BUILD_RUSTC','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_BUILD_RUSTC_WRAPPER','CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER','CARGO_PROFILE_RELEASE_DEBUG','CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO'];
// Keep the existing environment object schema (string or null values). Target
// override values can contain paths or credentials, so record only digests.
export function captureBuildEnvironment(source=process.env){
 const result=Object.fromEntries(envKeys.map(key=>[key,source[key]??null]));
 if(source.CARGO_PROFILE_RELEASE_OPT_LEVEL!==undefined)result.CARGO_PROFILE_RELEASE_OPT_LEVEL=source.CARGO_PROFILE_RELEASE_OPT_LEVEL;
 for(const [name,value] of Object.entries(source).sort(([a],[b])=>a.localeCompare(b))){
  if(!/^CARGO_TARGET_[A-Z0-9_]+_(?:RUSTFLAGS|LINKER)$/i.test(name)||value===undefined||value===null)continue;
  const key=name.toUpperCase();
  if(Object.hasOwn(result,key))throw Error('Ambiguous target-specific Cargo environment override.');
  result[key]='sha256:'+sha256(String(value));
 }
 return result;
}
export async function captureSourceInputs(sourceRoot,sourceEnvironment=process.env){
 return {...await captureRustSourceInputs({sourceRoot}),environment:captureBuildEnvironment(sourceEnvironment)};
}
export function assertStableCapture(before,after){assertStableRustSourceInputs(before,after);}
export async function captureBuild({sourceRoot=PROJECT,output,standalone=false,onMetadata}={}){
 assertNoCompilerSelectionOverrides(process.env);
 sourceRoot=path.resolve(sourceRoot);await noLinks(sourceRoot);
 const owned=path.join(sourceRoot,'artifacts/rust-migration-continuation');output??=path.join(owned,'build-'+randomUUID());
 if(!path.isAbsolute(output)||path.dirname(output)!==owned||!/^build-[a-f0-9-]{36}$/.test(path.basename(output)))throw Error('New owned build-UUID directory required.');
 if(process.env.CARGO_BUILD_TARGET)throw Error('Default native output layout required; CARGO_BUILD_TARGET must be unset.');
 if(process.env.CARGO_TARGET_DIR&&path.resolve(sourceRoot,'rust',process.env.CARGO_TARGET_DIR)!==path.join(sourceRoot,'rust/target'))throw Error('Existing single Rust target required.');
 const cargo=path.join(process.env.USERPROFILE??'','.cargo/bin/cargo.exe'),rustup=path.join(process.env.USERPROFILE??'','.cargo/bin/rustup.exe'),rust=path.join(sourceRoot,'rust');let executionEnvironment={...process.env};
 await noLinks(output);await mkdir(owned,{recursive:true});await mkdir(output,{recursive:false});
 const before=await captureSourceInputs(sourceRoot,executionEnvironment),beganEvidenceAt=new Date().toISOString();await writeFile(path.join(output,'inputs-before.json'),json(before),{flag:'wx'});
 const command=async(binary,args,label)=>{
  try{const result=await exec(binary,args,{cwd:rust,env:executionEnvironment,windowsHide:true,maxBuffer:64*1024*1024,encoding:'utf8'});await writeFile(path.join(output,label+'.stdout.log'),result.stdout,{flag:'wx'});await writeFile(path.join(output,label+'.stderr.log'),result.stderr,{flag:'wx'});return {stdout:result.stdout,exitCode:0};}
  catch(error){await writeFile(path.join(output,label+'.stdout.log'),String(error.stdout??''),{flag:'wx'});await writeFile(path.join(output,label+'.stderr.log'),String(error.stderr??''),{flag:'wx'});await writeFile(path.join(output,label+'.failure.json'),json({exitCode:error.code??null,signal:error.signal??null}),{flag:'wx'});throw Error(label+' failed; no build receipt.');}
 };
 const compilerPath=(await command(rustup,['which','--toolchain','1.101.0','rustc'],'rustup-which-rustc')).stdout.trim(),plan=planPinnedCargoBuild({compilerPath,environment:executionEnvironment});executionEnvironment=plan.environment;
 const compilerRecord=await fileRecord(compilerPath,'rustc.exe');
 const version=(await command(cargo,['+1.101.0','-V'],'cargo-version')).stdout.trim(),compiler=(await command(compilerPath,['-Vv'],'effective-rustc-version')).stdout.trim();
 if(!version.startsWith('cargo 1.101.0 ')||!compiler.startsWith('rustc 1.101.0 '))throw Error('Pinned Rust toolchain identity required.');
 const metadataArgs=standalone?[...plan.metadataArgs,'--features','musebench-desktop/standalone']:plan.metadataArgs,metadata=(await command(cargo,metadataArgs,'cargo-metadata')).stdout,parsed=JSON.parse(metadata);
 if(path.resolve(parsed.workspace_root)!==rust||path.resolve(parsed.target_directory)!==path.join(rust,'target')||!parsed.resolve?.nodes?.length||!parsed.packages?.length)throw Error('Complete locked all-target Cargo metadata and existing target required.');
 const metadataFile=path.join(output,'cargo-metadata.json');await writeFile(metadataFile,metadata,{flag:'wx'});
 // Only an exact clean checkout can mint a native-only runtime identity.
 const sourceCommit=await assertCleanContinuationSource(sourceRoot).catch(()=>null);
 const sourceFingerprint=fingerprint(before.files);
 executionEnvironment.MUSEBENCH_NATIVE_SOURCE_COMMIT=sourceCommit??'';
 executionEnvironment.MUSEBENCH_NATIVE_SOURCE_FINGERPRINT=sourceFingerprint;
 executionEnvironment.MUSEBENCH_NATIVE_CARGO_METADATA=sha256(metadata);
 executionEnvironment.MUSEBENCH_NATIVE_COMPILER_SHA256=compilerRecord.sha256;
 executionEnvironment.MUSEBENCH_NATIVE_RESOURCE_FINGERPRINT=fingerprint(before.compiledResources.files);
 const lock=before.files.find(file=>file.path==='Cargo.lock');
 const cargoResolution={schemaVersion:1,scope:'cargo-metadata-locked-all-targets',lockSha256:lock.sha256,metadataSha256:sha256(metadata)};
 onMetadata?.(metadataFile,{...cargoResolution});
 const args=standalone?[...plan.buildArgs,'--features','standalone','--bin','MuseBenchPilot']:plan.buildArgs;await command(cargo,args,'release-build');
 const after=await captureSourceInputs(sourceRoot);assertStableCapture(before,after);await writeFile(path.join(output,'inputs-after.json'),json(after),{flag:'wx'});
 const record=async name=>fileRecord(path.join(sourceRoot,name),name),exe=await record('rust/target/release/MuseBenchPilot.exe'),pdb=await record('rust/target/release/MuseBenchPilot.pdb');
 const rel=file=>path.relative(sourceRoot,file).split(path.sep).join('/'),stdout=await record(rel(path.join(output,'release-build.stdout.log'))),stderr=await record(rel(path.join(output,'release-build.stderr.log')));
 const generated=before.compiledResources.schemaVersion===2?await collectGpuiShaderOutput({sourceRoot,cargoOutputPath:stdout.path}):undefined;
 const compiledResources=generated?await collectRustCompiledResources({sourceRoot,generated}):before.compiledResources;
 if(generated&&!isDeepStrictEqual(generated.executable,exe))throw Error('Shader linkage and captured final executable disagree.');

 const receipt={schemaVersion:1,sourceCommit,sourceInputsStable:true,files:before.files,compiledResources,executable:exe,pdb,sourceFingerprint:fingerprint(before.files),cargoResolution,build:{command:[cargo,...args],cwd:'rust',exitCode:0,logs:{stdout,stderr},metadataCommand:[cargo,...metadataArgs],metadataExitCode:0,beganEvidenceAt,finishedEvidenceAt:new Date().toISOString(),rustc:compiler,cargo:version,environment:before.environment,effectiveCompiler:{...compilerRecord,path:compilerPath,version:compiler,selection:plan.selection,wrappersDisabled:true},cargoManifestDir:path.join(rust,'crates/musebench-desktop'),allConfigurationResourceSuperset:true},limitation:'Unsigned local pre/post source, literal/fixed-generated resource, executable/PDB and actual command-exit evidence; not publisher authentication or compiler reproducibility.'};
 // Keep the build outputs and inputs stable through the actual receipt write.
 assertStableCapture(before,await captureSourceInputs(sourceRoot));if(!isDeepStrictEqual(compilerRecord,await fileRecord(compilerPath,'rustc.exe')))throw Error('Effective compiler bytes changed before receipt.');if(!isDeepStrictEqual(exe,await record(exe.path))||!isDeepStrictEqual(pdb,await record(pdb.path)))throw Error('Build outputs changed before receipt.');
 if(generated&&!isDeepStrictEqual(generated,await collectGpuiShaderOutput({sourceRoot,cargoOutputPath:stdout.path})))throw Error('Generated shader evidence changed before receipt.');
 if(sourceCommit)await assertCleanContinuationSource(sourceRoot,sourceCommit);
 if(standalone){
  const {inspectStandaloneBuild}=await import('./native-release/standalone-graph.mjs');
  receipt.executableFlavor='standalone-workspace';
  receipt.standaloneGraph=await inspectStandaloneBuild(sourceRoot,generated);
 }else if(generated){
  const {inspectWryHostIpc}=await import('./native-release/standalone-graph.mjs');
  const compilerOutput=generated.cargoOutput.text.trim().split(/\r?\n/).map(line=>JSON.parse(line));
  const audit=inspectWryHostIpc(compilerOutput,await readFile(path.join(sourceRoot,exe.path)),false);
  await writeFile(path.join(output,'wry-host-ipc.json'),json(audit),{flag:'wx'});
 }
 const receiptFile=path.join(output,'rust-build-receipt.json');await writeFile(receiptFile,json(receipt),{flag:'wx'});return {receiptFile,cargoMetadataFile:metadataFile,executable:exe,pdb,sourceInputsStable:true,...(standalone?{executableFlavor:receipt.executableFlavor,standaloneGraph:receipt.standaloneGraph}:{})};
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href){
 try{const flags=process.argv.slice(2);if(flags.length>1||(flags.length===1&&flags[0]!=='--standalone'))throw Error('Usage: node capture-rust-continuation-build.mjs [--standalone] (frozen sources required)');console.log(json(await captureBuild({standalone:flags.length===1})));}catch(error){console.error(error.message);process.exitCode=1;}
}
