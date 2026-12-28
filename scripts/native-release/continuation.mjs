// Local experimental continuation only. No builds, downloads, GUI, installer,
// credentials, installed profiles, publication, or dependency injection adapters.
import {readFile,lstat,readdir,mkdir,writeFile,realpath} from 'node:fs/promises';
import path from 'node:path';
import {createRequire,isBuiltin} from 'node:module';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {execFile} from 'node:child_process';
import {promisify,isDeepStrictEqual} from 'node:util';
import {randomUUID,createHash} from 'node:crypto';
import {CURRENT_OWNED_BROKER_SOURCE,COMPILED_SOURCE_TOTAL_LIMIT,COMPILED_SOURCE_FILE_LIMIT,safeRelative,within,noLinks,inventory,fileRecord,verifyFilesBounded,sha256,fingerprint,PINNED_RUNTIME,ENTRYPOINTS,validatePilotPackage,compiledResourceReferences,validateCompiledResources,validateCompiledResourceInputs,fixedGpuiShaderGenerator,selectedGpuiShaderArtifact,selectedGpuiShaderOutput,validateGpuiShaderOutput,selectedGpuiFinalExecutable,locateGpuiShaderBuffers,verifyGpuiShaderExecutable} from '../rust-pilot-artifact.mjs';
import {assembleNativePackage} from './package.mjs';
import {vendoredRustInput} from '../rust-pilot-artifact.mjs';
import {WORK_RENDER_PATHS,MEDIA_RENDER_PATHS} from '../../src/compat/work-render-runtime-config.mjs';

const require=createRequire(import.meta.url),ts=require('typescript'),exec=promisify(execFile);
const PROJECT=path.resolve(fileURLToPath(new URL('../../',import.meta.url)));
const exists=async file=>{try{await lstat(file);return true;}catch(error){if(error.code==='ENOENT')return false;throw error;}};
const ordered=items=>items.sort((a,b)=>a.path<b.path?-1:a.path>b.path?1:0);
const licenseName=/(^|\/)(?:licen[cs]e[^/]*|copying[^/]*|notice[^/]*|copyright[^/]*)$/i;
const relative=(root,file)=>safeRelative(path.relative(root,file).split(path.sep).join('/'));

// Each call owns a fresh, private checkpoint. A file/tree is observed once per
// checkpoint while every collector still compares its own original expectation.
const stableCollections=new WeakMap();
export async function assertStableCollections(collections,extra=[]){
 const files=new Map(),trees=new Map();
 const observed={
  async file(file,name){const key=path.resolve(file);if(!files.has(key))files.set(key,fileRecord(key,name));return files.get(key);},
  async tree(directory){const key=path.resolve(directory);if(!trees.has(key))trees.set(key,inventory(key));return trees.get(key);},
 };
 for(const collection of collections){const check=stableCollections.get(collection);if(!check)throw Error('Unknown source collection.');await check(observed);}
 await verifyFilesBounded(extra,async item=>{
  const current=await observed.file(item.file,item.path);
  if(current.sha256!==item.sha256||current.bytes!==item.bytes)throw Error('Comparison source changed.');
 });
}

// These selectors are not full terms. Require reviewed exact term records plus
// their component copyright/selector; the enclosing audit pins all provenance.
export function validateCanvasNoticeCoverage(audit){
 const required={
 "freetype": {
  "version": "264b5fbf5b912b39f98d038bf75d39be0a73f21b",
  "files": [
   {
    "path": "git/freetype/LICENSE.TXT",
    "sha256": "bd36c8b474855fa294c2ec5c184544478ef3720aad37d65a6296a4f264fd2d3b",
    "bytes": 2149
   },
   {
    "path": "git/freetype/docs/FTL.TXT",
    "sha256": "5a5ee54c5001bbad1cdc1a57cc3dd4c42199b2da09d39c7ee41fab002d02967f",
    "bytes": 6743
   },
   {
    "path": "git/freetype/docs/GPLv2.TXT",
    "sha256": "c4120c6752c910c299e3bd9cb3a46ff262c268303ca2069b61f92f10a5656c18",
    "bytes": 17994
   }
  ]
 },
 "siphasher": {
  "version": "1.0.3",
  "files": [
   {
    "path": "cargo/siphasher-1.0.3/COPYING",
    "sha256": "c962ee4d1d05ddc138b202b2540219ebc57893fcf97b364852094a9a94ce1365",
    "bytes": 281
   },
   {
    "path": "canonical/MIT.txt",
    "sha256": "b05785f9f18e6716bab63424b11454513b9943a222595b70411009202fc592b5",
    "bytes": 1078
   },
   {
    "path": "canonical/Apache-2.0.txt",
    "sha256": "074e6e32c86a4c0ef8b3ed25b721ca23aca83df277cd88106ef7177c354615ff",
    "bytes": 10280
   }
  ]
 }
};
 for(const [name,expected]of Object.entries(required)){
  const component=audit.components?.find(c=>c.name===name&&c.version===expected.version);
  for(const term of expected.files){const record=audit.files?.find(f=>f.path===term.path);if(!component?.files?.includes(term.path)||record?.sha256!==term.sha256||record?.bytes!==term.bytes)throw Error('Canvas component full license terms missing or changed: '+name+' '+term.path);}
 }
}

async function canvasNoticeAudit(sourceRoot,binarySha256,sbomSha256){
 const base='licenses/native-continuation/canvas-1.1.0',bytes=await readFile(path.join(sourceRoot,base,'manifest.json'));
 if(sha256(bytes)!=='b037ae8b4d127deefbefa67e6fa80e4a58dfe50e80476cd471c0de19ffd34aba')throw Error('Canvas notice audit must match the reviewed exact producer SBOM.');
 const audit=JSON.parse(bytes);if(audit.binarySha256!==binarySha256||audit.sbomSha256!==sbomSha256||audit.complete!==true||audit.unresolved.length)throw Error('Canvas notice audit runtime binding mismatch.');
 validateCanvasNoticeCoverage(audit);
 const records=[];for(const file of audit.files){safeRelative(file.path);const actual=await fileRecord(path.join(sourceRoot,base,file.path),base+'/'+file.path);if(actual.sha256!==file.sha256||actual.bytes!==file.bytes)throw Error('Canvas notice audit file changed.');records.push(actual);}
 records.push(await fileRecord(path.join(sourceRoot,base,'manifest.json'),base+'/manifest.json'));
 if(JSON.stringify((await inventory(path.join(sourceRoot,base))).sort())!==JSON.stringify([...audit.files.map(f=>f.path),'manifest.json'].sort()))throw Error('Canvas notice audit membership changed.');
 return {files:records,licensePaths:[...new Set(audit.components.flatMap(c=>c.files).map(name=>base+'/'+name))]};
}

// Reviewed upstream exception for an npm tarball that omitted its license text.
// Registry gitHead plus a pinned upstream tree bind every shipped source blob;
// this does not claim publisher authentication or silently replace a license.
export async function validateNpmLicenseSupplement({sourceRoot,packagePath,localComparisonOnly=false}){
 if(packagePath==='node_modules/lazy-val'){
  if(localComparisonOnly!==true)throw Error('lazy-val declared-SPDX supplement is local comparison only.');
  const base='docs/validation/rust-gpui/licenses/npm/lazy-val-1.0.5',manifest=await fileRecord(path.join(sourceRoot,base,'manifest.json'),base+'/manifest.json');
  if(manifest.sha256!=='8ea4477a414c4fc4f9b84199fad89c023133d905f8806cb6a35d6752ba6d843f')throw Error('Pinned local npm supplement provenance mismatch.');
  const audit=JSON.parse(await readFile(path.join(sourceRoot,manifest.path))),files=[manifest];for(const expected of audit.files){safeRelative(expected.path);const record=await fileRecord(path.join(sourceRoot,base,expected.path),base+'/'+expected.path);if(record.bytes!==expected.bytes||record.sha256!==expected.sha256)throw Error('Local npm supplement provenance hash mismatch.');files.push(record);}
  if(JSON.stringify(await inventory(path.join(sourceRoot,base)))!==JSON.stringify([...audit.files.map(file=>file.path),'manifest.json'].sort()))throw Error('Local npm supplement provenance membership changed.');
  const json=async name=>JSON.parse(await readFile(path.join(sourceRoot,name),'utf8')),provenance=await json(base+'/provenance.json'),registry=await json(base+'/registry.json'),tree=await json(base+'/tree.json'),pkg=await json(packagePath+'/package.json'),lock=await json('package-lock.json');
  if(pkg.name!=='lazy-val'||pkg.version!=='1.0.5'||pkg.license!=='MIT'||pkg.author!=='Vladimir Krivosheev'||registry.gitHead!=='b69ad4119f1b19bdab13c61ee2fcc88d46b89071'||registry.dist.integrity!==lock.packages?.[packagePath]?.integrity||tree.truncated!==false||tree.tree.some(item=>licenseName.test(item.path))||provenance.publicationLicenseClearance!==false)throw Error('Local npm supplement version/identity mismatch.');
  if('sha512-'+createHash('sha512').update(await readFile(path.join(sourceRoot,base,'package.tgz'))).digest('base64')!==registry.dist.integrity)throw Error('Local npm archive integrity mismatch.');
  const upstream=await readFile(path.join(sourceRoot,base,'upstream-package.json'));if(tree.tree.find(item=>item.path==='package.json')?.sha!==createHash('sha1').update(`blob ${upstream.length}\0`).update(upstream).digest('hex'))throw Error('Local npm upstream source/tree binding mismatch.');
  if(JSON.stringify(await inventory(path.join(sourceRoot,packagePath)))!==JSON.stringify(provenance.installedArchiveFiles.map(file=>file.path)))throw Error('Local npm archive source membership changed.');
  for(const expected of provenance.installedArchiveFiles){const record=await fileRecord(path.join(sourceRoot,packagePath,expected.path),packagePath+'/'+expected.path);if(record.bytes!==expected.bytes||record.sha256!==expected.sha256)throw Error('Local npm installed archive source bytes changed.');}
  return {files,licensePaths:[base+'/canonical-MIT.txt'],exception:{package:'lazy-val',version:'1.0.5',publisherTextMissing:true,publicationLicenseClearance:false,scope:'local-continuation-comparison-only',provenance:base+'/provenance.json'}};
 }
 if(packagePath!=='node_modules/@nodable/entities')throw Error('No reviewed exact npm license supplement.');
 const base='licenses/native-continuation/nodable-entities-3.1.0',pins={'registry.json':'cd4da47c204cb1f8e78e8e1d779df058edd1c079a3beac2d464e8ae37ad1ba8a','tree.json':'10c49f7c9010cabd1363e4a5dfa8499d8424c1b9e7ba5d7b80ca2f18f95bf0e2','upstream-package.json':'548526ce0e1cad9ffe904fba19067013c9fea336eafd3cd52a337ec44406c9ed','LICENSE.txt':'750cb3fb6362804957ef52caaf9b5c824015be44d494637330d7cd8834d31d40'},files=[];
 for(const [name,digest]of Object.entries(pins)){const record=await fileRecord(path.join(sourceRoot,base,name),base+'/'+name);if(record.sha256!==digest)throw Error('Pinned npm license provenance hash mismatch.');files.push(record);}
 const json=async name=>{await noLinks(path.join(sourceRoot,name));return JSON.parse(await readFile(path.join(sourceRoot,name),'utf8'));};
 const registry=await json(base+'/registry.json'),tree=await json(base+'/tree.json'),pkg=await json(packagePath+'/package.json'),lock=await json('package-lock.json'),provenance=await json(base+'/provenance.json');
 if(registry.name!==pkg.name||pkg.version!=='3.1.0'||registry.version!==pkg.version||registry.gitHead!=='ac48e7ea591da372be023a481875c747535812b3'||registry.dist.integrity!==lock.packages?.[packagePath]?.integrity||pkg.license!=='MIT'||tree.truncated!==false||provenance.gitHead!==registry.gitHead||provenance.integrity!==registry.dist.integrity||provenance.publisherAuthenticated!==false)throw Error('Exact npm package/lock/upstream license binding mismatch.');
 const source=await inventory(path.join(sourceRoot,packagePath,'src')),expected=tree.tree.filter(item=>item.type==='blob'&&item.path.startsWith('Entity/src/'));
 if(source.length!==expected.length)throw Error('Shipped npm source inventory differs from upstream tree.');
 for(const name of source){const bytes=await readFile(path.join(sourceRoot,packagePath,'src',name)),blob=createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');if(expected.find(item=>item.path==='Entity/src/'+name)?.sha!==blob)throw Error('Shipped npm source blob differs from exact upstream revision.');}
 const license=await readFile(path.join(sourceRoot,base,'LICENSE.txt')),blob=createHash('sha1').update(`blob ${license.length}\0`).update(license).digest('hex');if(tree.tree.find(item=>item.path==='LICENSE')?.sha!==blob)throw Error('License blob differs from exact upstream revision.');
 files.push(await fileRecord(path.join(sourceRoot,base,'provenance.json'),base+'/provenance.json'));return {files,licensePaths:[base+'/LICENSE.txt']};
}

// Evaluate only bounded, syntactically closed string sets. Never evaluate source.
function fixedStrings(node,tree,seen=new Set()){
 if(!node)return null;
 if(ts.isStringLiteralLike(node))return [node.text];
 if(ts.isParenthesizedExpression(node))return fixedStrings(node.expression,tree,seen);
 if(ts.isConditionalExpression(node)){const a=fixedStrings(node.whenTrue,tree,seen),b=fixedStrings(node.whenFalse,tree,seen);return a&&b?[...new Set([...a,...b])]:null;}
 if(ts.isIdentifier(node)){
  if(seen.has(node.text))return null;const next=new Set([...seen,node.text]);let scope=node.parent;
  while(scope){
   if(tree.fileName==='src/compat/work-render-worker.mjs'&&ts.isFunctionDeclaration(scope)&&scope.name?.text==='packageVersion'&&scope.parameters.length===1&&scope.parameters[0].name.getText(tree)===node.text){
    const values=[];let closed=true;function parameterUses(n){if(ts.isIdentifier(n)&&n.text===node.text){const p=n.parent;if(ts.isPropertyAccessExpression(p)&&p.name===n){}else if(ts.isCallExpression(p)&&p.expression.getText(tree)==='require.resolve'&&p.arguments.length===1&&p.arguments[0]===n){}else if(ts.isBinaryExpression(p)&&p.operatorToken.kind===ts.SyntaxKind.EqualsEqualsEqualsToken){}else closed=false;}ts.forEachChild(n,parameterUses);}parameterUses(scope.body);function calls(n){if(ts.isIdentifier(n)&&n.text==='packageVersion'&&n!==scope.name){if(!ts.isCallExpression(n.parent)||n.parent.expression!==n||n.parent.arguments.length!==1)closed=false;else{const args=fixedStrings(n.parent.arguments[0],tree,next);if(!args)closed=false;else values.push(...args);}}ts.forEachChild(n,calls);}calls(tree);const unique=[...new Set(values)].sort();return closed&&JSON.stringify(unique)===JSON.stringify(['docx','pptxgenjs'])?unique:null;
   }
   if(ts.isForOfStatement(scope)&&ts.isVariableDeclarationList(scope.initializer)&&scope.initializer.flags&ts.NodeFlags.Const&&scope.initializer.declarations[0]?.name.getText(tree)===node.text){if(!ts.isArrayLiteralExpression(scope.expression))return null;const values=scope.expression.elements.map(item=>fixedStrings(item,tree,next));return values.every(Boolean)&&values.length<=32?values.flat():null;}
   if(ts.isArrowFunction(scope)){
    const binding=scope.parameters[0]?.name,slot=binding&&ts.isArrayBindingPattern(binding)?binding.elements.findIndex(element=>ts.isBindingElement(element)&&element.name.getText(tree)===node.text):-1;
    if(binding?.getText(tree)===node.text||slot>=0){const call=scope.parent;if(ts.isCallExpression(call)&&ts.isPropertyAccessExpression(call.expression)&&['map','flatMap'].includes(call.expression.name.text)&&ts.isArrayLiteralExpression(call.expression.expression)){const values=call.expression.expression.elements.map(item=>fixedStrings(slot<0?item:ts.isArrayLiteralExpression(item)?item.elements[slot]:null,tree,next));return values.every(Boolean)&&values.length<=32?values.flat():null;}return null;}
   }
   if(ts.isFunctionLike(scope)&&scope.parameters.some(parameter=>parameter.name.getText(tree)===node.text))return null;
   const candidates=[];function find(n){if(ts.isVariableDeclaration(n)&&ts.isIdentifier(n.name)&&n.name.text===node.text)candidates.push(n.parent.flags&ts.NodeFlags.Const?n.initializer:null);if(n!==scope&&(ts.isFunctionLike(n)||ts.isBlock(n)))return;ts.forEachChild(n,find);}find(scope);if(candidates.length===1)return fixedStrings(candidates[0],tree,next);if(candidates.length>1)return null;scope=scope.parent;
  }
  return null;
 }
 if(ts.isTemplateExpression(node)){let values=[node.head.text];for(const span of node.templateSpans){const parts=fixedStrings(span.expression,tree,seen);if(!parts||values.length*parts.length>32)return null;values=values.flatMap(value=>parts.map(part=>value+part+span.literal.text));}return values;}
 if(ts.isBinaryExpression(node)&&node.operatorToken.kind===ts.SyntaxKind.PlusToken){const a=fixedStrings(node.left,tree,seen),b=fixedStrings(node.right,tree,seen);return a&&b&&a.length*b.length<=32?a.flatMap(x=>b.map(y=>x+y)):null;}
 // Fixed array.map callback bindings used for the closed Personal HTML fixture corpus.
 return null;
}

/** Deterministic source closure plus complete installed npm package trees.
 * npm package internals are distributed whole (including binary/support/license
 * files); their declared dependency closure is lock-version checked separately.
 * Unknown dynamic source imports/resources reject rather than disappear. */
export async function collectModuleGraph({sourceRoot,entries,resources=[],localComparisonOnly=false}={}){
 if(!path.isAbsolute(sourceRoot))throw Error('Absolute source root required.');sourceRoot=path.resolve(sourceRoot);await noLinks(sourceRoot);
 const files=new Map(),lowercaseFiles=new Set(),queue=[],trees=new Map(),packages=new Map();let lock;
 async function add(name,scan=true){safeRelative(name);const file=path.join(sourceRoot,name);await noLinks(file);const stat=await lstat(file);if(stat.isDirectory()){const names=await inventory(file);trees.set(name,names);for(const child of names)await add(name+'/'+child,scan);return;}if(!stat.isFile())throw Error('Regular source input required.');if(files.has(name))return;const lowercaseName=name.toLowerCase();if(lowercaseFiles.has(lowercaseName))throw Error('Case-insensitive source collision.');files.set(name,await fileRecord(file,name));lowercaseFiles.add(lowercaseName);if(scan&&/\.[cm]?js$/.test(name))queue.push(name);}
 async function dependency(specifier,from,optional=false){
  if(isBuiltin(specifier))return;
  if(specifier==='electron')return; // Electron builtin in the fixed retained child.
  if(!/^(?:@[a-zA-Z0-9_.-]+\/)?[a-zA-Z0-9_.-]+(?:\/[^\\:]*)?$/.test(specifier))throw Error('Unsafe package import.');
  const name=specifier.startsWith('@')?specifier.split('/').slice(0,2).join('/'):specifier.split('/')[0];let cursor=path.dirname(path.join(sourceRoot,from)),directory;
  while(within(sourceRoot,cursor)){const candidate=path.join(cursor,'node_modules',name);if(await exists(path.join(candidate,'package.json'))){directory=candidate;break;}if(cursor===sourceRoot)break;cursor=path.dirname(cursor);}
  if(!directory){if(optional)return;throw Error(`Missing portable dependency: ${name}`);}
  const output=relative(sourceRoot,directory);if(packages.has(output))return;await noLinks(directory);const pkg=JSON.parse(await readFile(path.join(directory,'package.json'),'utf8'));
  lock??=JSON.parse(await readFile(path.join(sourceRoot,'package-lock.json'),'utf8'));
  if(pkg.name!==name||!pkg.version||lock.packages?.[output]?.version!==pkg.version)throw Error(`Package lock identity mismatch: ${output}`);
  const inventoryNames=await inventory(directory),names=inventoryNames.filter(p=>!p.startsWith('node_modules/'));const licenses=names.filter(p=>licenseName.test(p));
  if(!licenses.length&&pkg.license==='MIT')for(const readme of names.filter(p=>/^readme(?:\.[^/]+)?$/i.test(p))){const text=(await readFile(path.join(directory,readme),'utf8')).replace(/\s+/g,' ');if(/Permission is hereby granted, free of charge/i.test(text)&&/THE SOFTWARE IS PROVIDED ["“]AS IS["”]/i.test(text)&&/all copies or substantial portions/i.test(text))licenses.push(readme);}
  let supplement;if(!licenses.length&&(name==='@nodable/entities'||name==='lazy-val'&&localComparisonOnly===true))supplement=await validateNpmLicenseSupplement({sourceRoot,packagePath:output,localComparisonOnly});
  if(!licenses.length&&name==='@napi-rs/canvas-win32-x64-msvc'){
   const parentPath='node_modules/@napi-rs/canvas',parent=JSON.parse(await readFile(path.join(sourceRoot,parentPath,'package.json'),'utf8'));
   if(pkg.version!=='1.1.0'||parent.version!==pkg.version||lock.packages?.[parentPath]?.version!==pkg.version||parent.optionalDependencies?.[name]!==pkg.version||parent.repository?.url!==pkg.repository?.url||parent.license!=='MIT'||pkg.license!=='MIT')throw Error('Native canvas split-package license identity mismatch.');
   const sbomBytes=await readFile(path.join(directory,'sbom.cdx.json')),sbom=JSON.parse(sbomBytes),binary=await fileRecord(path.join(directory,'skia.win32-x64-msvc.node'),output+'/skia.win32-x64-msvc.node');
   if(sbom.components?.find(c=>c.name==='skia.win32-x64-msvc.node')?.hashes?.find(h=>h.alg==='SHA-256')?.content!==binary.sha256)throw Error('Native canvas binary/SBOM binding mismatch.');
   const license=await fileRecord(path.join(sourceRoot,parentPath,'LICENSE'),parentPath+'/LICENSE'),audit=await canvasNoticeAudit(sourceRoot,binary.sha256,sha256(sbomBytes));supplement={files:[license,...audit.files],licensePaths:[license.path,...audit.licensePaths]};
  }
  if(!licenses.length&&!supplement)throw Error(`Missing npm license text: ${name}`);
  for(const record of supplement?.files??[])await add(record.path,false);
  packages.set(output,{name,version:pkg.version,path:output,licensePaths:[...licenses.map(p=>output+'/'+p),...(supplement?.licensePaths??[])],...(supplement?.exception?{licenseException:supplement.exception}:{})});
  trees.set(output,inventoryNames);for(const child of names)await add(output+'/'+child,false);
  for(const dep of Object.keys(pkg.dependencies??{}).sort())await dependency(dep,output+'/package.json');
  for(const dep of Object.keys(pkg.optionalDependencies??{}).sort())await dependency(dep,output+'/package.json',true);
  for(const dep of Object.keys(pkg.peerDependencies??{}).sort())await dependency(dep,output+'/package.json',pkg.peerDependenciesMeta?.[dep]?.optional===true);
  await add('package-lock.json',false);
 }
 for(const name of entries??[])await add(name);for(const name of resources)await add(name,false);
 for(let index=0;index<queue.length;index++){
  const name=queue[index],text=await readFile(path.join(sourceRoot,name),'utf8'),tree=ts.createSourceFile(name,text,ts.ScriptTarget.Latest,true,ts.ScriptKind.JS),imports=[],urls=[];
  function visit(node){
   if((ts.isImportDeclaration(node)||ts.isExportDeclaration(node))&&node.moduleSpecifier)imports.push(node.moduleSpecifier);
   if(ts.isCallExpression(node)&&(node.expression.kind===ts.SyntaxKind.ImportKeyword||ts.isIdentifier(node.expression)&&node.expression.text==='require'||ts.isPropertyAccessExpression(node.expression)&&node.expression.getText(tree)==='require.resolve')){if(node.arguments.length!==1)throw Error(`Unknown dynamic import in ${name}`);imports.push(node.arguments[0]);}
   if(ts.isNewExpression(node)&&ts.isIdentifier(node.expression)&&node.expression.text==='URL'&&node.arguments?.length===2&&node.arguments[1].getText(tree)==='import.meta.url')urls.push(node.arguments[0]);
   ts.forEachChild(node,visit);
  }visit(tree);
  for(const [nodes,resource]of [[imports,false],[urls,true]])for(const node of nodes){const values=fixedStrings(node,tree);if(!values?.length)throw Error(`Unknown dynamic ${resource?'resource':'import'} in ${name}: ${node.getText(tree).slice(0,180)}`);for(const specifier of values){if(!resource&&isBuiltin(specifier))continue;if(specifier.startsWith('.')){const target=path.resolve(sourceRoot,path.dirname(name),specifier);if(!within(sourceRoot,target))throw Error('Source import escapes source root.');const output=relative(sourceRoot,target);if(output.startsWith('node_modules/'))await dependency(output.slice(13),'package.json');await add(output,!resource);}else if(resource||/^[a-z][a-z\d+.-]*:|^[\\/]/i.test(specifier))throw Error('External resource/import is not portable.');else await dependency(specifier,name);}}
 }
 const records=ordered([...files.values()]);
 const result={files:records,packages:[...packages.values()].sort((a,b)=>a.path<b.path?-1:1),fingerprint:fingerprint(records),async assertStable(){await assertStableCollections([result]);}};
 stableCollections.set(result,async observed=>{
  for(const [name,names] of trees){
   if(JSON.stringify(await observed.tree(path.join(sourceRoot,name)))!==JSON.stringify(names))throw Error(`Source inventory membership changed: ${name}`);
  }
  await verifyFilesBounded(records,async expected=>{
   const current=await observed.file(path.join(sourceRoot,expected.path),expected.path);
   if(current.sha256!==expected.sha256||current.bytes!==expected.bytes)throw Error(`Source input changed: ${expected.path}`);
  });
 });
 return result;
}

export async function assertCleanContinuationSource(sourceRoot,expectedCommit){
 await noLinks(sourceRoot);if(!path.isAbsolute(sourceRoot)||path.resolve(await realpath(sourceRoot))!==path.resolve(sourceRoot))throw Error('Canonical source root required.');
 const git=async args=>(await exec('git',args,{cwd:sourceRoot,windowsHide:true,maxBuffer:8*1024*1024})).stdout.trim();
 const root=await git(['rev-parse','--show-toplevel']),commit=await git(['rev-parse','HEAD']);
 if(path.resolve(root)!==path.resolve(sourceRoot)||!/^[a-f0-9]{40}$/.test(commit)||(expectedCommit&&expectedCommit!==commit)||await git(['status','--porcelain','--untracked-files=normal']))throw Error('Continuation requires the clean exact source candidate commit.');
 return commit;
}

/** Conservative compile-input superset: literal macros across every cfg,
 * including test corpora. Embedded source text makes the proof independently
 * re-derivable from the sealed receipt without the development checkout. */
export async function collectRustCompiledResources({sourceRoot=PROJECT,generated,sourceOnly=false}={}){
 if(!path.isAbsolute(sourceRoot))throw Error('Absolute source root required.');await noLinks(sourceRoot);
 const sources=[],sourceRecords=[];let sourceBytes=0;
 const pending=[];
 async function visit(directory){await noLinks(directory);for(const entry of await readdir(directory,{withFileTypes:true})){
  if(['target','.git'].includes(entry.name))continue;const file=path.join(directory,entry.name);await noLinks(file);
  if(entry.isDirectory())await visit(file);else if(entry.name.endsWith('.rs')){
   if(pending.length>=50000)throw Error('Compiled resource source budget exceeded.');
   pending.push(file);
  }
 }}
 await visit(path.join(sourceRoot,'rust'));
 await verifyFilesBounded(pending,async file=>{
  await noLinks(file);
  const name=relative(sourceRoot,file),size=(await lstat(file)).size;
  if(size>COMPILED_SOURCE_FILE_LIMIT||(sourceBytes+=size)>COMPILED_SOURCE_TOTAL_LIMIT)throw Error('Compiled resource source budget exceeded.');
  const bytes=await readFile(file),text=new TextDecoder('utf-8',{fatal:true}).decode(bytes);
  if(bytes.length!==size||Buffer.from(text).compare(bytes))throw Error('Compiled resource source encoding changed.');
  sources.push({path:name,text});
  sourceRecords.push(await fileRecord(file,name));
 });
 ordered(sources);ordered(sourceRecords);
 const files=[];for(const name of compiledResourceReferences(sources))files.push(await fileRecord(path.join(sourceRoot,name),name));
 const gpui=fixedGpuiShaderGenerator(sources),proof={schemaVersion:gpui?2:1,scope:gpui?'rust-includes-fixed-gpui-shaders':'rust-literal-includes-all-configurations',sources,files};
 validateCompiledResourceInputs(proof,[...sourceRecords,...files]);
 if(gpui&&!sourceOnly){if(!generated)throw Error('Generated GPUI shader build proof required.');const fresh=await collectGpuiShaderOutput({sourceRoot,cargoOutputPath:generated.cargoOutput.record.path});if(!isDeepStrictEqual(fresh,generated))throw Error('Generated shader provenance changed.');proof.generated=generated;validateCompiledResources(proof,[...sourceRecords,...files,...generated.records]);}
 return proof;
}

// Runs only after the actual selected Cargo release build. No directory glob,
// registry fallback, synthesized shader constants, or SDK byte pin.
export async function collectGpuiShaderOutput({sourceRoot=PROJECT,cargoOutputPath}={}){
 if(!path.isAbsolute(sourceRoot))throw Error('Absolute shader source root required.');safeRelative(cargoOutputPath);await noLinks(sourceRoot);
 const boundedText=async(name,max)=>{safeRelative(name);const file=path.join(sourceRoot,name);await noLinks(file);if((await lstat(file)).size>max)throw Error('Generated shader evidence budget exceeded.');const bytes=await readFile(file),text=new TextDecoder('utf-8',{fatal:true}).decode(bytes);if(!Buffer.from(text).equals(bytes))throw Error('Generated shader encoding mismatch.');const record=await fileRecord(file,name);if(record.bytes!==bytes.length||record.sha256!==sha256(bytes))throw Error('Generated shader evidence changed.');return {record,text};};
 const cargoOutput=await boundedText(cargoOutputPath,8*1024*1024),selected=selectedGpuiShaderArtifact(cargoOutput.text,sourceRoot),depInfo=await boundedText(relative(sourceRoot,selected.depInfo),2*1024*1024);
 const outputPath=selectedGpuiShaderOutput(depInfo.text,selected.library,sourceRoot),output=await boundedText(relative(sourceRoot,outputPath),2*1024*1024),finalDepInfo=await boundedText('rust/target/release/MuseBenchPilot.d',2*1024*1024),library=await fileRecord(selected.library,relative(sourceRoot,selected.library));
 const executablePath=selectedGpuiFinalExecutable(cargoOutput.text,sourceRoot);await noLinks(executablePath);if((await lstat(executablePath)).size>256*1024*1024)throw Error('Shader final executable budget exceeded.');const executableBytes=await readFile(executablePath),executable=await fileRecord(executablePath,relative(sourceRoot,executablePath)),linkage=locateGpuiShaderBuffers(output.text,executableBytes);
 const records=ordered([cargoOutput.record,depInfo.record,output.record,finalDepInfo.record,library,executable]),result={schemaVersion:2,scope:'local-gpui-0.3.11-release-shaders-final-exe',sourceRoot:path.resolve(sourceRoot),cargoOutput,depInfo,finalDepInfo,output,library,executable,linkage,records};validateGpuiShaderOutput(result,records);verifyGpuiShaderExecutable(result,executableBytes);return result;
}

export async function captureRustSourceInputs({sourceRoot=PROJECT}={}){
 const files=[],pending=[];if(!path.isAbsolute(sourceRoot))throw Error('Absolute source root required.');const rustRoot=path.join(sourceRoot,'rust');
 async function visit(directory){await noLinks(directory);for(const entry of await readdir(directory,{withFileTypes:true})){
  const file=path.join(directory,entry.name),name=relative(rustRoot,file),vendored=vendoredRustInput('rust/'+name);
  if(['target','.git'].includes(entry.name)){if(vendored)throw Error('Unsupported vendor build or metadata directory.');continue;}await noLinks(file);
  if(entry.isDirectory())await visit(file);else if(vendored||/\.(rs|toml)$/.test(entry.name)||entry.name==='Cargo.lock')pending.push({file,name});
 }}await visit(rustRoot);
 await verifyFilesBounded(pending,async ({file,name})=>{files.push(await fileRecord(file,name));});
 ordered(files);
 return {files,compiledResources:await collectRustCompiledResources({sourceRoot,sourceOnly:true})};
}
export function assertStableRustSourceInputs(before,after){if(!isDeepStrictEqual(before,after))throw Error('Rust source/resource membership or bytes changed; no stable receipt.');}

const compilerSelectionKeys=['RUSTC','CARGO_BUILD_RUSTC','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','CARGO_BUILD_RUSTC_WRAPPER','CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER'];
export function assertNoCompilerSelectionOverrides(environment=process.env){
 for(const [name,value]of Object.entries(environment))if(compilerSelectionKeys.includes(name.toUpperCase())&&value!==undefined&&value!==null&&String(value)!=='')throw Error('Inherited compiler selection/wrapper override is unsupported: '+name);
}
/** Plan only; the root capture must resolve, query and hash this direct compiler
 * executable before invoking Cargo. Explicit environment and CLI selection
 * override build.rustc configuration; empty wrapper vars disable config wrappers. */
export function planPinnedCargoBuild({compilerPath,environment=process.env}={}){
 assertNoCompilerSelectionOverrides(environment);
 if(typeof compilerPath!=='string'||!path.isAbsolute(compilerPath)||path.resolve(compilerPath)!==compilerPath||path.basename(compilerPath).toLowerCase()!=='rustc.exe')throw Error('Absolute direct Rust compiler executable required.');
 const env=Object.fromEntries(Object.entries(environment).filter(([name])=>!compilerSelectionKeys.includes(name.toUpperCase())));
 Object.assign(env,{RUSTC:compilerPath,CARGO_BUILD_RUSTC:compilerPath,RUSTC_WRAPPER:'',RUSTC_WORKSPACE_WRAPPER:'',CARGO_BUILD_RUSTC_WRAPPER:'',CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER:''});
 const prefix=['+1.101.0','--config','build.rustc='+JSON.stringify(compilerPath)];
 return {compilerPath,environment:env,metadataArgs:[...prefix,'metadata','--locked','--offline','--format-version','1'],buildArgs:[...prefix,'build','--locked','--offline','--release','-p','musebench-desktop','--message-format=json-render-diagnostics'],selection:'direct-queried-hashed-RUSTC-and-CARGO_BUILD_RUSTC-plus-CLI-config; configuration-wrappers-disabled'};
}

/** Fixed host and child roots, including the sibling-launched presenter whose
 * path is constructed by the host rather than an ECMAScript import. Scan each
 * child as source so its imports/resources cannot disappear from the guard. */
export async function collectContinuationSourceInputs({sourceRoot=PROJECT}={}){
 return collectModuleGraph({sourceRoot,entries:[ENTRYPOINTS.worker,WORK_RENDER_PATHS.entryPath,'electron/work-presenter-fixture-main.mjs','src/compat/work-render-runtime-config.mjs'],resources:['dist-editor','node_modules/electron/dist','node_modules/electron/package.json','node_modules/electron/LICENSE','native/bin/MuseBenchJob.exe','native/bin/MuseBenchJob.build.json','native/windows-job.cs','LICENSE','LICENSE-SCOPE.md','package.json','package-lock.json']});
}

/** Independently collect current runtime inputs; never accepts a dependency manifest. */
export async function collectContinuationInputs({sourceRoot=PROJECT,ownedBrokerReceipt}={}){
 const graph=await collectContinuationSourceInputs({sourceRoot});
 const read=async name=>JSON.parse(await readFile(path.join(sourceRoot,name),'utf8'));
 const electron=await read('node_modules/electron/package.json'),lock=await read('package-lock.json');
 if(!/^\d+\.\d+\.\d+$/.test(electron.version)||lock.packages?.['node_modules/electron']?.version!==electron.version||(await readFile(path.join(sourceRoot,'node_modules/electron/dist/version'),'utf8')).trim()!==electron.version)throw Error('Exact locked Electron runtime version mismatch.');
 for(const name of ['electron.exe','LICENSE','LICENSES.chromium.html','icudtl.dat','resources.pak','snapshot_blob.bin','v8_context_snapshot.bin'])if(!graph.files.some(f=>f.path==='node_modules/electron/dist/'+name&&f.bytes>0))throw Error(`Missing Electron support/license file: ${name}`);
 if(process.platform!=='win32')throw Error('Windows runtime executable version verification required.');
 const script="$ErrorActionPreference='Stop'; (Get-Item -LiteralPath $env:MUSEBENCH_CONTINUATION_ELECTRON_FILE).VersionInfo.ProductVersion";
 const version=(await exec(path.join(process.env.SystemRoot??'C:/Windows','System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-NonInteractive','-Command',script],{windowsHide:true,timeout:30000,env:{...process.env,MUSEBENCH_CONTINUATION_ELECTRON_FILE:path.join(sourceRoot,WORK_RENDER_PATHS.electronPath)}})).stdout.trim();
 if(version!==electron.version)throw Error('Electron executable version differs from locked runtime.');
 const records=new Map(graph.files.map(f=>[f.path,f])),helper=await read('native/bin/MuseBenchJob.build.json');
 if(helper.schemaVersion!==1||helper.source!=='native/windows-job.cs'||helper.exeSha256!==records.get(WORK_RENDER_PATHS.helperPath)?.sha256||helper.sourceSha256!==records.get(helper.source)?.sha256)throw Error('Owned helper source/build receipt mismatch.');
 let brokerReceipt;
 if(ownedBrokerReceipt){
  if(!path.isAbsolute(ownedBrokerReceipt)||path.resolve(sourceRoot)!==path.resolve(PROJECT))throw Error('Exact checkout and absolute owned broker receipt required.');
  await noLinks(ownedBrokerReceipt);brokerReceipt=JSON.parse(await readFile(ownedBrokerReceipt,'utf8'));
  const {verifyOwnedBrokerFixture}=await import('../build-owned-broker-fixture.mjs');await verifyOwnedBrokerFixture(brokerReceipt);
  if(ownedBrokerReceipt!==path.join(brokerReceipt.directory,'build.json')||brokerReceipt.sourceSha256!==CURRENT_OWNED_BROKER_SOURCE)throw Error('Owned broker identity mismatch.');
  for(const [output,file] of [[WORK_RENDER_PATHS.helperPath,brokerReceipt.executable],['native/bin/MuseBenchJob.build.json',ownedBrokerReceipt]]){
   const relative=path.relative(sourceRoot,file).split(path.sep).join('/');if(relative.startsWith('../')||path.isAbsolute(relative))throw Error('Owned broker input escapes checkout.');
   records.set(output,{...await fileRecord(file,output),sourcePath:relative});
  }
 }
 for(const [name,digest]of [['node.exe',PINNED_RUNTIME.sha256],['LICENSE',PINNED_RUNTIME.licenseSha256]])if((await fileRecord(path.join(sourceRoot,'artifacts/rust-migration/runtime-download',name),'runtime/'+name)).sha256!==digest)throw Error('Pinned Node runtime mismatch.');
 const runtimeConfig={schemaVersion:1,mode:'sealed',appId:'local.musebench.rust-pilot',fixtureOnly:true,nodePath:'runtime/node.exe',editorBundle:'dist-editor',...WORK_RENDER_PATHS,runtimeHashes:Object.fromEntries(Object.entries(WORK_RENDER_PATHS).map(([key,name])=>[key,records.get(name).sha256]))};
 const mediaRoot='artifacts/rust-work-render/media-runtime',media=[];let mediaNames;
 if(await exists(path.join(sourceRoot,mediaRoot))){
  const pins={'ffmpeg.exe':'05f4251bce9293c2ab492cb17ca7724a0ffd0d06c881ba2ee83b82a89c2fc740','ffprobe.exe':'51e0780cd881f83749b029ed716cbb841c2eac6289f418050f2f2961b158896b','LICENSE':'8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903','README.txt':'c9dd4a230f66f8f15f43fbfa56fa9d15edfac2b19a52297e03237f5988cbdac7','provenance.json':'a4ca51679bd6eba401ff6b2f24c69ba9441979007d28ac91ad4582daf521a12c'};
  mediaNames=await inventory(path.join(sourceRoot,mediaRoot));if(JSON.stringify(mediaNames)!==JSON.stringify(Object.keys(pins).sort()))throw Error('Fixed staged media support/provenance inventory mismatch.');
  for(const [name,digest]of Object.entries(pins)){const record=await fileRecord(path.join(sourceRoot,mediaRoot,name),'runtime/media/'+name);if(record.sha256!==digest)throw Error('Exact locally staged Gyan 9.0 runtime/license hash mismatch.');media.push({...record,sourcePath:mediaRoot+'/'+name});}
  Object.assign(runtimeConfig,MEDIA_RENDER_PATHS);for(const [key,name]of Object.entries(MEDIA_RENDER_PATHS))runtimeConfig.runtimeHashes[key]=media.find(f=>f.path===name).sha256;
 }
 const files=ordered([...records.values(),...media]);
 const result={...graph,files,fingerprint:fingerprint(files),async assertStable(){await assertStableCollections([result]);},electronVersion:electron.version,runtimeConfig};
 stableCollections.set(result,async observed=>{await stableCollections.get(graph)(observed);if(brokerReceipt){const {verifyOwnedBrokerFixture}=await import('../build-owned-broker-fixture.mjs');await verifyOwnedBrokerFixture(brokerReceipt);}if(mediaNames&&JSON.stringify(await observed.tree(path.join(sourceRoot,mediaRoot)))!==JSON.stringify(mediaNames))throw Error('Staged media runtime membership changed.');for(const record of media){const current=await observed.file(path.join(sourceRoot,record.sourcePath),record.path);if(current.bytes!==record.bytes||current.sha256!==record.sha256)throw Error('Staged media runtime changed.');}});
 await result.assertStable();return result;
}

function dependencyDeclaration(pilot,collection){
 const names=collection.files.filter(f=>f.bytes>0).map(f=>f.path),editor=names.filter(n=>n.startsWith('dist-editor/')),electron=names.filter(n=>n.startsWith('node_modules/electron/')),other=names.filter(n=>!editor.includes(n)&&!electron.includes(n));
 const cost={processCost:'included-in-full-feature-measurement',resourceCost:'included-in-full-feature-measurement'};
 const licenses=[...new Set(['LICENSE','LICENSE-SCOPE.md',...collection.packages.flatMap(p=>p.licensePaths)])];
 for(const name of [...names,'native-runtime.json'])if(!pilot.files.some(f=>f.path===name))throw Error('Continuation dependency omitted from sealed pilot manifest.');
 const media=names.filter(n=>n.startsWith('runtime/media/'));
 return {schemaVersion:1,files:[],retained:[{kind:'node',version:PINNED_RUNTIME.version,files:['runtime/node.exe',...other.filter(n=>!media.includes(n))],licensePaths:['runtime/LICENSE',...licenses],...cost},{kind:'webview',version:'WebView2 prerequisite / sealed editor',files:editor,licensePaths:['LICENSE',...licenses.filter(n=>n.includes('@fontsource'))],...cost},{kind:'export',version:'Electron '+collection.electronVersion+(media.length?' / local Gyan FFmpeg 9.0':''),files:[...electron,...media],licensePaths:['node_modules/electron/LICENSE','node_modules/electron/dist/LICENSE','node_modules/electron/dist/LICENSES.chromium.html',...(media.length?['runtime/media/LICENSE','runtime/media/README.txt']:[])],...cost}],roles:{trustedServices:[ENTRYPOINTS.worker],editorBundle:editor,renderWorker:['electron/work-render-worker.mjs',WORK_RENDER_PATHS.entryPath],electron},webview2:{minimumVersion:'134.0.0.0'}};
}

export async function assembleContinuation({sourceRoot=PROJECT,buildReceipt,cargoMetadataFile,supplementalLicenseDirectory,ownedBrokerReceipt}={}){
 const commit=await assertCleanContinuationSource(sourceRoot);
 if(!buildReceipt||!cargoMetadataFile)throw Error('Explicit current Rust build receipt and bound Cargo metadata are required.');
 const {packagePilot}=await import('../package-rust-pilot.mjs');
 const destination=path.join(sourceRoot,'artifacts/rust-migration-continuation','pilot-'+randomUUID());
 const pilot=await packagePilot({sourceRoot,destination,buildReceipt,cargoMetadataFile,supplementalLicenseDirectory,ownedBrokerReceipt,continuation:true});
 const collection=await collectContinuationInputs({sourceRoot,ownedBrokerReceipt});
 for(const input of collection.files){const sealed=pilot.files.find(f=>f.path===input.path);if(!sealed||sealed.sha256!==input.sha256||sealed.bytes!==input.bytes)throw Error('Continuation collection changed after pilot sealing.');}
 const config=await readFile(path.join(destination,'native-runtime.json'),'utf8');if(config!==JSON.stringify(collection.runtimeConfig,null,2)+'\n')throw Error('Continuation runtime configuration changed.');
 await assertCleanContinuationSource(sourceRoot,commit);
 const manifestBytes=await readFile(path.join(destination,'manifest.json'));
 const ownedDestination=path.join(PROJECT,'artifacts/rust-migration-continuation','native-'+randomUUID());
 const receipt=await assembleNativePackage({ownedDestination,buildReceipt:{directory:destination,manifestSha256:sha256(manifestBytes),sourceRoot,commit,version:JSON.parse(await readFile(path.join(sourceRoot,'package.json'),'utf8')).version},dependencyManifest:dependencyDeclaration(pilot,collection)});
 await collection.assertStable();return {...receipt,continuationPilotDirectory:destination};
}

async function runCli(){
 const args=process.argv.slice(2),command=args.shift(),options={};
 try{
  while(args.length){const flag=args.shift(),key={'--build-receipt':'buildReceipt','--cargo-metadata':'cargoMetadataFile','--supplemental-licenses':'supplementalLicenseDirectory','--owned-broker-receipt':'ownedBrokerReceipt'}[flag];if(!key||!args.length)throw Error('Usage: continuation.mjs inspect | assemble --build-receipt <absolute> --cargo-metadata <absolute> [--supplemental-licenses <absolute>] [--owned-broker-receipt <absolute>]');options[key]=args.shift();}
  if(command==='inspect'){if(Object.keys(options).length)throw Error('Inspect accepts no build inputs.');const c=await collectContinuationInputs();console.log(JSON.stringify({scope:'current-source-inspection-not-candidate',files:c.files.length,bytes:c.files.reduce((n,f)=>n+f.bytes,0),packages:c.packages.length,fingerprint:c.fingerprint,electronVersion:c.electronVersion,runtimeConfig:c.runtimeConfig},null,2));}
  else if(command==='assemble'){const r=await assembleContinuation(options);console.log(JSON.stringify({scope:r.scope,packageDirectory:r.packageDirectory,pilotDirectory:r.continuationPilotDirectory,manifestSha256:r.manifestSha256,publicationAvailable:false,installerBuilt:false},null,2));}
  else throw Error('Expected inspect or assemble command.');
 }catch(error){console.error('Continuation packaging rejected: '+error.message);process.exitCode=1;}
}
// Assembly imports this collector again. Finish module evaluation before waiting
// for that back-import, while the command retains its normal rejection handling.
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href)void runCli();
