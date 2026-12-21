import { reviewedSeahashNotice } from './rust-pilot-seahash-notice.mjs';
import { reviewedSimdNotice } from './rust-pilot-simd-notice.mjs';
// Build-time, offline integration of the independently collected upstream notices.
import {readFile,lstat} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {safeRelative,noLinks,within,fileRecord,sha256} from './rust-pilot-artifact.mjs';
import {assertSupplementalCoverage,selectedMissingPackagesFromCorpus} from './rust-pilot-license-coverage.mjs';

const key=pkg=>[pkg.name,pkg.version,pkg.source].join('\0');
const decodeHtml=text=>text.replace(/&#(x[0-9a-f]+|\d+);|&(amp|lt|gt|quot|apos);/gi,(full,numeric,named)=>numeric?String.fromCodePoint(numeric[0].toLowerCase()==='x'?parseInt(numeric.slice(1),16):Number(numeric)):({amp:'&',lt:'<',gt:'>',quot:'"',apos:"'"}[named.toLowerCase()]));
const gitBlob=bytes=>createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');
const snapshots=[
 {id:'anes-exact-transfer-20261115',directory:'docs/validation/rust-gpui/licenses/evidence/anes-0.1.6',sha256:'40bc8e1bd339d079378d11cd55fa01c53f91a2a5d7f41771d99ea53a3bdc9f75',only:'anes@0.1.6'},
 {id:'initial-pinned-notices',directory:'artifacts/rust-migration/supplemental-licenses',sha256:'7db73c1f888bb1c6a1364a103de8e8afc7dd06a9350d0899ce9f94b325172c08'},
 {id:'remaining-source-discovery',directory:'artifacts/rust-migration/supplemental-license-discovery',sha256:'e5b0281fdf4e3bf6897eee837c0eadabfaadd7e8e8a2282c536e5baff0f0e243'},
];
// Exact archive/revision review, not a producer-selected repository rename.
const anesTransfer=Object.freeze({name:'anes',version:'0.1.6',source:'registry+https://github.com/rust-lang/crates.io-index',checksum:'4b46cbb362ab8752921c97e041f5e366ee6297bd428a31275b9fcf1e380f7299',revision:'378ac7461ecac29fde9e10df7b08359d1315a9ad',repository:'https://github.com/zrzka/anes-rs',repositoryId:217554563,canonicalRepository:'https://github.com/qwandor/anes-rs'});
export function reviewedGitHubTransfer(pkg){
 const entry=anesTransfer;
 if(pkg?.name!==entry.name||pkg.version!==entry.version||pkg.source!==entry.source||pkg.checksum!==entry.checksum||pkg.archiveSha256!==entry.checksum||pkg.vcsRevision!==entry.revision||pkg.repository!==entry.repository)return null;
 return {requestedUrl:`https://api.github.com/repos/zrzka/anes-rs/git/trees/${entry.revision}?recursive=1`,finalUrl:`https://api.github.com/repositories/${entry.repositoryId}/git/trees/${entry.revision}?recursive=1`,repositoryId:entry.repositoryId,canonicalRepository:entry.canonicalRepository,repositoryIdentityUrl:`https://api.github.com/repositories/${entry.repositoryId}`,canonicalApiUrl:'https://api.github.com/repos/qwandor/anes-rs',canonicalTreeUrl:`https://api.github.com/repos/qwandor/anes-rs/git/trees/${entry.revision}`};
}
export function validateGitHubTransferEvidence(pkg,retrieval,{redirectBytes,repositoryBytes,tree}={}){
 const plan=reviewedGitHubTransfer(pkg),fail=()=>{throw Error('Supplemental reviewed GitHub transfer provenance mismatch.');};
 const exact=(value,keys)=>value&&Object.getPrototypeOf(value)===Object.prototype&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
 if(!plan||!exact(retrieval,['schemaVersion','kind','requestedUrl','finalUrl','repositoryId','canonicalRepository','redirect','repositoryIdentity'])||retrieval.schemaVersion!==1||retrieval.kind!=='reviewed-github-repository-transfer'||retrieval.requestedUrl!==plan.requestedUrl||retrieval.finalUrl!==plan.finalUrl||retrieval.repositoryId!==plan.repositoryId||retrieval.canonicalRepository!==plan.canonicalRepository||!exact(retrieval.redirect,['status','location','body'])||retrieval.redirect.status!==301||retrieval.redirect.location!==plan.finalUrl||!exact(retrieval.repositoryIdentity,['url','response'])||retrieval.repositoryIdentity.url!==plan.repositoryIdentityUrl)fail();
 for(const [record,bytes]of [[retrieval.redirect.body,redirectBytes],[retrieval.repositoryIdentity.response,repositoryBytes]]){
  if(!exact(record,['path','bytes','sha256'])||!Buffer.isBuffer(bytes)||record.bytes!==bytes.length||bytes.length>5*1024*1024||record.sha256!==sha256(bytes))fail();safeRelative(record.path);
 }
 let redirect,repository;try{redirect=JSON.parse(redirectBytes);repository=JSON.parse(repositoryBytes);}catch{fail();}
 if(redirect?.message!=='Moved Permanently'||redirect.url!==plan.finalUrl||repository?.id!==plan.repositoryId||repository.full_name!=='qwandor/anes-rs'||repository.html_url!==plan.canonicalRepository||repository.url!==plan.canonicalApiUrl||repository.fork!==false||tree?.url!==plan.canonicalTreeUrl||tree.sha!==pkg.vcsRevision||tree.truncated!==false||!Array.isArray(tree.tree))fail();
 return plan;
}
// Only the collector invokes this network helper. Integration remains offline.
export async function retrieveReviewedGitHubTransfer(pkg,{fetcher=fetch}={}){
 const plan=reviewedGitHubTransfer(pkg);if(!plan)throw Error('Unreviewed GitHub transfer retrieval refused.');
 async function request(url,redirect,status){
  const response=await fetcher(url,{headers:{'User-Agent':'MuseBench-P1-license-provenance'},redirect,signal:AbortSignal.timeout(30000)});
  if(response.status!==status||response.redirected||response.url&&response.url!==url)throw Error('Reviewed GitHub transfer HTTP/redirect mismatch.');
  if(status===301&&response.headers.get('location')!==plan.finalUrl)throw Error('Reviewed GitHub transfer redirect is not the pinned repository route.');
  const bytes=Buffer.from(await response.arrayBuffer());if(bytes.length>5*1024*1024)throw Error('Reviewed GitHub transfer response exceeds bounded size.');return bytes;
 }
 const redirectBytes=await request(plan.requestedUrl,'manual',301),repositoryBytes=await request(plan.repositoryIdentityUrl,'error',200),bytes=await request(plan.finalUrl,'error',200);
 const capture=(name,bytes)=>({record:{path:`provenance/github-transfer/anes-0.1.6/${name}.json`,bytes:bytes.length,sha256:sha256(bytes)},bytes});
 const redirect=capture('redirect',redirectBytes),repository=capture('repository',repositoryBytes);
 const retrieval={schemaVersion:1,kind:'reviewed-github-repository-transfer',requestedUrl:plan.requestedUrl,finalUrl:plan.finalUrl,repositoryId:plan.repositoryId,canonicalRepository:plan.canonicalRepository,redirect:{status:301,location:plan.finalUrl,body:redirect.record},repositoryIdentity:{url:plan.repositoryIdentityUrl,response:repository.record}};
 let tree;try{tree=JSON.parse(bytes);}catch{throw Error('Reviewed GitHub transfer tree body is not JSON.');}
 validateGitHubTransferEvidence(pkg,retrieval,{redirectBytes,repositoryBytes,tree});return{bytes,retrieval,files:[redirect,repository]};
}
function httpsUrl(value){let url;try{url=new URL(value);}catch{throw Error('Invalid supplemental source URL.');}if(url.protocol!=='https:'||url.username||url.password||url.search||url.hash)throw Error('Invalid supplemental source URL.');return url;}
function archiveUrls(bytes){
 const section=bytes.toString('utf8').split(/^\[package\]\s*$/m)[1]?.split(/^\[/m)[0];if(!section)throw Error('Supplemental repository archive package section missing.');const result={};
 for(const field of ['repository','homepage']){const entries=[...section.matchAll(new RegExp('^'+field+'\\s*=\\s*(.*)$','gm'))];if(entries.length>1)throw Error('Supplemental repository archive duplicate declaration.');if(entries.length){try{result[field]=JSON.parse(entries[0][1].trim());}catch{throw Error('Supplemental repository archive URL must be a normalized string.');}if(typeof result[field]!=='string')throw Error('Supplemental repository archive URL must be a string.');}}
 return result;
}
export function createSupplementalOutputs(){
 const mapping=new Map(),records=[],reserved=new Map();
 return{mapping,records,register(file,record,owner){
  safeRelative(record?.path);if(!Number.isSafeInteger(record.bytes)||record.bytes<0||!/^[0-9a-f]{64}$/.test(record.sha256)||typeof owner!=='string'||!owner)throw Error('Invalid supplemental output reservation.');
  const name=record.path.toLowerCase(),previous=reserved.get(name);
  if(previous){if(previous.owner!==owner||previous.record.path!==record.path||previous.record.bytes!==record.bytes||previous.record.sha256!==record.sha256)throw Error('Supplemental output collision.');return;}
  for(const other of reserved.keys())if(name.startsWith(other+'/')||other.startsWith(name+'/'))throw Error('Supplemental output collision.');
  const stored={path:record.path,bytes:record.bytes,sha256:record.sha256};reserved.set(name,{owner,record:stored});mapping.set(stored.path,file);records.push(stored);
 }};
}

export async function integrateSupplementalLicenses({sourceRoot,directory,licenses,bindings,selectWindowsPackages}){
 const defaultDirectory=path.join(sourceRoot,'artifacts/rust-migration/supplemental-licenses');directory??=defaultDirectory;
 if(!path.isAbsolute(directory)||!within(sourceRoot,directory))throw Error('Supplemental directory must remain within source root.');await noLinks(directory);
 const manifestFile=path.join(directory,'manifest.json');let bytes;try{await noLinks(manifestFile);const stat=await lstat(manifestFile);if(!stat.isFile()||stat.size>8*1024*1024)throw Error('Supplemental manifest size/path rejected.');bytes=await readFile(manifestFile);}catch(error){if(error.code==='ENOENT'&&directory===defaultDirectory)return null;throw error;}
 const supplement=JSON.parse(bytes);if(supplement.schemaVersion!==1||supplement.target!=='x86_64-pc-windows-msvc'||supplement.lockSha256!==licenses.lockSha256||!Array.isArray(supplement.packages)||supplement.packages.length>5000||!Array.isArray(supplement.sdkComponents)||supplement.sdkComponents.length>50||!Array.isArray(supplement.unresolved))throw Error('Supplemental license lock/manifest binding mismatch.');
 const current=new Map(licenses.packages.map(pkg=>[key(pkg),pkg])),outputs=createSupplementalOutputs(),{mapping,records}=outputs,seen=new Set(),covered=[];outputs.register(manifestFile,await fileRecord(manifestFile,'licenses/supplemental/manifest.json'),'manifest');
 async function include(record,owner){
  safeRelative(record?.path);if(record.path==='manifest.json'||!Number.isSafeInteger(record.bytes)||record.bytes<0||record.bytes>5*1024*1024||!/^[0-9a-f]{64}$/.test(record.sha256))throw Error('Invalid supplemental mapped file.');
  const file=path.join(directory,record.path);await noLinks(file);const stat=await lstat(file);if(!stat.isFile()||stat.size>5*1024*1024)throw Error('Supplemental file size/path rejected.');const output='licenses/supplemental/'+record.path,actual=await fileRecord(file,output);
  if(actual.bytes!==record.bytes||actual.sha256!==record.sha256)throw Error('Supplemental content hash mismatch.');
  outputs.register(file,actual,owner);return{file,output,bytes:await readFile(file)};
 }
 let selection=null,expectedPackages,expectedSdkComponents;
 if(supplement.scope==='missing-selected-windows-metadata'){
  if(typeof selectWindowsPackages!=='function'||supplement.inventory?.kind!=='bound-corpus')throw Error('Supplemental coverage requires independent Windows selection and bound corpus.');
  const corpusFile=await include(supplement.inventory,'corpus'),corpus=JSON.parse(corpusFile.bytes);if(supplement.inventory.sha256!==supplement.corpusIndexSha256)throw Error('Supplemental coverage corpus digest mismatch.');
  const corpusPackages=new Map(corpus.packages?.map(pkg=>[key(pkg),pkg]));if(corpusPackages.size!==current.size||[...current].some(([id,pkg])=>corpusPackages.get(id)?.checksum!==pkg.checksum)||JSON.stringify((corpus.missingTexts??[]).map(key).sort())!==JSON.stringify(licenses.missingTexts.map(key).sort()))throw Error('Supplemental coverage corpus differs from current all-target inventory.');
  selection=await selectWindowsPackages();if(selection.target!==supplement.target||selection.lockSha256!==licenses.lockSha256||selection.authority!=='fresh-locked-offline-cargo'||!/^[0-9a-f]{64}$/.test(selection.metadataSha256)||!Array.isArray(selection.packages))throw Error('Supplemental coverage Windows selection binding mismatch.');
  const selectedPackages=selection.packages.map(pkg=>{const actual=current.get(key(pkg));if(!actual)throw Error('Supplemental coverage selected package absent from current all-target inventory.');return actual;});expectedPackages=selectedMissingPackagesFromCorpus(corpus,{lockSha256:licenses.lockSha256,selectedPackages});
  const wrapper=selectedPackages.find(pkg=>pkg.name==='webview2-com-sys');if(wrapper&&wrapper.version!=='0.38.2')throw Error('Supplemental coverage SDK wrapper requires reviewed version mapping.');expectedSdkComponents=wrapper?[{name:'Microsoft.Web.WebView2',version:'1.0.3650.58'}]:[];
 }else if(supplement.scope==='explicit-archive-packages'){
  // This policy attests only the declared subset; it makes no selected-target completeness claim.
  expectedPackages=supplement.packages.map(pkg=>current.get(key(pkg)));expectedSdkComponents=supplement.sdkResults??[];
 }else throw Error('Unsupported supplemental coverage scope.');
 const coverage=assertSupplementalCoverage(supplement,{expectedPackages,expectedSdkComponents,scope:supplement.scope});
 for(const pkg of supplement.packages){
  const id=key(pkg),target=current.get(id),binding=bindings.get(id);if(seen.has(id)||!target||pkg.checksum!==target.checksum||!Array.isArray(pkg.files))throw Error('Supplemental package identity binding mismatch.');seen.add(id);
  if(pkg.source?.startsWith('registry+')&&(!pkg.checksum||pkg.archiveSha256!==target.checksum||!binding||pkg.registryManifestSha256!==binding.registryManifestSha256))throw Error('Supplemental registry/archive/package identity binding mismatch.');
  if(!pkg.files.length)continue;
  if(!pkg.source?.startsWith('registry+'))throw Error('Supplemental upstream text requires registry archive binding.');
  if(pkg.status==='collected-reviewed-license-only-successor'){
   if(pkg.vcsMetadataSha256!==binding.vcsMetadataSha256)throw Error('Reviewed successor VCS binding mismatch.');
   const vcsFile=path.join(binding.packageRoot,'.cargo_vcs_info.json');await noLinks(vcsFile);const vcsBytes=await readFile(vcsFile),vcs=JSON.parse(vcsBytes);
   if(sha256(vcsBytes)!==binding.vcsMetadataSha256||vcs.git?.sha1!==pkg.vcsRevision||(vcs.path_in_vcs??'')!==(pkg.vcsPath??'')||vcs.git?.dirty)throw Error('Reviewed successor archive revision mismatch.');
   const manifestFile=path.join(binding.packageRoot,'Cargo.toml');await noLinks(manifestFile);const manifest=await readFile(manifestFile);
   if(sha256(manifest)!==binding.registryManifestSha256||archiveUrls(manifest).repository!==(pkg.name==='seahash'?'https://gitlab.redox-os.org/redox-os/seahash':'https://github.com/lu-zero/simd_helpers'))throw Error('Reviewed successor repository binding mismatch.');
   const proof=await (pkg.name==='seahash'?reviewedSeahashNotice:reviewedSimdNotice)(sourceRoot,pkg,{noLink:noLinks}),successor=pkg.reviewedSuccessor;
   if(successor?.releaseRevision!==proof.releaseRevision||successor.noticeRevision!==proof.noticeRevision||Object.keys(successor.files??{}).sort().join('|')!==Object.keys(proof.files).sort().join('|')||pkg.files.length!==1)throw Error('Reviewed successor metadata mismatch.');
   for(const [name,expected] of Object.entries(proof.files)){const mapped=await include(successor.files[name],'reviewed-successor-'+name);if(!mapped.bytes.equals(expected))throw Error('Reviewed successor proof mismatch.');}
   const record=pkg.files[0],license=successor.files.LICENSE;
   if(record.path!==license.path||record.bytes!==license.bytes||record.sha256!==license.sha256||record.sourcePath!=='LICENSE'||record.sourceUrl!==(proof.sourceUrl??`https://raw.githubusercontent.com/lu-zero/simd_helpers/${proof.noticeRevision}/LICENSE`)||record.sourceSha256!==proof.noticeSha256||record.sourceGitBlobSha1!==proof.blobSha1)throw Error('Reviewed successor notice binding mismatch.');
   const included=await include(record,'reviewed-successor-LICENSE');target.files.push({path:included.output,sourcePath:'LICENSE',bytes:record.bytes,sha256:record.sha256,sourceUrl:record.sourceUrl,sourceGitBlobSha1:record.sourceGitBlobSha1,provenance:'publisher-merged-license-only-successor'});
   covered.push({name:pkg.name,version:pkg.version,source:pkg.source});continue;
  }
  if(pkg.status!=='collected-exact-revision-notices'||!/^[0-9a-f]{40}$/.test(pkg.vcsRevision)||pkg.vcsMetadataSha256!==binding.vcsMetadataSha256)throw Error('Supplemental VCS archive binding mismatch.');
  const vcsFile=path.join(binding.packageRoot,'.cargo_vcs_info.json');await noLinks(vcsFile);const vcsBytes=await readFile(vcsFile),vcs=JSON.parse(vcsBytes);if(sha256(vcsBytes)!==binding.vcsMetadataSha256||vcs.git?.sha1!==pkg.vcsRevision||(vcs.path_in_vcs??'')!==(pkg.vcsPath??''))throw Error('Supplemental revision differs from locked archive VCS metadata.');
  const repository=httpsUrl(pkg.repository);if(repository.hostname!=='github.com'||!/^\/[^/]+\/[^/]+\/?$/.test(repository.pathname))throw Error('Invalid supplemental source repository.');const repoPath=repository.pathname.replace(/\/$/,'').replace(/\.git$/,'');
  const archiveManifest=path.join(binding.packageRoot,'Cargo.toml');await noLinks(archiveManifest);const manifestBytes=await readFile(archiveManifest);if(sha256(manifestBytes)!==binding.registryManifestSha256)throw Error('Supplemental repository archive manifest changed.');
  const urls=archiveUrls(manifestBytes),field=urls.repository?'repository':'homepage',declared=urls[field],declaredUrl=httpsUrl(declared),parts=declaredUrl.pathname.split('/').filter(Boolean),mappingProof=pkg.repositoryMapping;
  if(declaredUrl.hostname!=='github.com'||parts.length<2||repoPath!=='/'+parts[0]+'/'+parts[1].replace(/\.git$/,'')||mappingProof?.field!==field||mappingProof.declaredUrl!==declared||mappingProof.archiveManifestSha256!==binding.registryManifestSha256)throw Error('Supplemental repository mapping differs from locked archive.');
  if(pkg.originalManifestSha256!==undefined&&pkg.originalManifestSha256!==binding.originalManifestSha256)throw Error('Supplemental original archive manifest mismatch.');
  if(field==='homepage'){
   const proof=mappingProof.sourceManifest,sourcePath=(pkg.vcsPath?pkg.vcsPath+'/':'')+'Cargo.toml';safeRelative(sourcePath);const originalFile=path.join(binding.packageRoot,'Cargo.toml.orig');await noLinks(originalFile);const original=await readFile(originalFile);
   if(!proof||proof.archiveSourcePath!=='Cargo.toml.orig'||proof.sourcePath!==sourcePath||proof.sourceUrl!=='https://raw.githubusercontent.com'+repoPath+'/'+pkg.vcsRevision+'/'+sourcePath||proof.bytes!==original.length||proof.sha256!==binding.originalManifestSha256||sha256(original)!==binding.originalManifestSha256||proof.sourceGitBlobSha1!==gitBlob(original))throw Error('Supplemental homepage source manifest lacks exact archive/revision binding.');
  }
  if(pkg.sourceReuse){
   const reuse=pkg.sourceReuse,snapshot=snapshots.find(item=>item.id===reuse.snapshotId&&item.sha256===reuse.manifestSha256);if(!snapshot||snapshot.only&&snapshot.only!==`${pkg.name}@${pkg.version}`)throw Error('Supplemental source reuse snapshot is not recognized.');
   const filename=path.join(sourceRoot,snapshot.directory,'manifest.json');await noLinks(filename);if((await lstat(filename)).size>8*1024*1024)throw Error('Supplemental source reuse snapshot size rejected.');const priorBytes=await readFile(filename);if(sha256(priorBytes)!==snapshot.sha256)throw Error('Supplemental source reuse snapshot manifest changed.');const prior=JSON.parse(priorBytes),items=prior.packages.filter(item=>key(item)===id&&item.checksum===pkg.checksum),item=items[0];
   if(items.length!==1||prior.lockSha256!==reuse.snapshotLockSha256||reuse.packageArchiveSha256!==pkg.archiveSha256||['archiveSha256','registryManifestSha256','vcsMetadataSha256','vcsRevision','vcsPath'].some(field=>item[field]!==pkg[field])||item.originalManifestSha256!==undefined&&item.originalManifestSha256!==pkg.originalManifestSha256||JSON.stringify(item.files)!==JSON.stringify(pkg.files)||JSON.stringify(item.sourceTree)!==JSON.stringify(pkg.sourceTree)||field==='homepage'&&JSON.stringify(item.repositoryMapping?.sourceManifest)!==JSON.stringify(mappingProof.sourceManifest))throw Error('Supplemental source reuse snapshot package evidence mismatch.');
   if(snapshot.only==='anes@0.1.6'){
    const records=[item.sourceTree?.response,item.sourceTree?.retrieval?.redirect?.body,item.sourceTree?.retrieval?.repositoryIdentity?.response],proof=[];
    for(const record of records){if(!record)throw Error('Reviewed anes provenance missing.');safeRelative(record.path);const file=path.join(sourceRoot,snapshot.directory,record.path);await noLinks(file);const bytes=await readFile(file);if(bytes.length!==record.bytes||sha256(bytes)!==record.sha256)throw Error('Reviewed anes provenance changed.');const out='licenses/supplemental/'+record.path;outputs.register(file,await fileRecord(file,out),'snapshot-proof:'+snapshot.id);proof.push(bytes);}
    const tree=JSON.parse(proof[0]);validateGitHubTransferEvidence(pkg,item.sourceTree.retrieval,{redirectBytes:proof[1],repositoryBytes:proof[2],tree});
    for(const notice of item.files){const entry=tree.tree.find(row=>row.path===notice.sourcePath);if(entry?.type!=='blob'||!['100644','100755'].includes(entry.mode)||entry.sha!==notice.sourceGitBlobSha1)throw Error('Reviewed anes tree notice binding changed.');}
   }
   const output='licenses/supplemental/provenance/'+snapshot.id+'.json';outputs.register(filename,await fileRecord(filename,output),'snapshot:'+snapshot.id);
  }else{
   const tree=pkg.sourceTree;if(supplement.collectionPolicy!=='fresh-pinned-tree'||!tree?.response)throw Error('Supplemental source reuse snapshot or explicit fresh tree evidence required.');
   const response=await include(tree.response,'fresh-tree'),body=JSON.parse(response.bytes),treeUrl='https://api.github.com/repos'+repoPath+'/git/trees/'+pkg.vcsRevision+'?recursive=1';
   if(tree.url!==treeUrl||tree.responseSha256!==sha256(response.bytes)||body.truncated!==false||!Array.isArray(body.tree)||body.sha!==tree.gitTreeSha1||!/^[0-9a-f]{40}$/.test(body.sha))throw Error('Supplemental fresh source tree proof mismatch.');
   if(tree.retrieval!==undefined||reviewedGitHubTransfer(pkg)){
    if(!tree.retrieval?.redirect?.body||!tree.retrieval?.repositoryIdentity?.response)throw Error('Supplemental reviewed GitHub transfer evidence missing.');
    const redirect=await include(tree.retrieval.redirect.body,'transfer-redirect'),repository=await include(tree.retrieval.repositoryIdentity.response,'transfer-repository');
    validateGitHubTransferEvidence(pkg,tree.retrieval,{redirectBytes:redirect.bytes,repositoryBytes:repository.bytes,tree:body});
   }
   const entries=new Map();for(const entry of body.tree){safeRelative(entry.path);if(entries.has(entry.path))throw Error('Supplemental fresh source tree duplicate path.');entries.set(entry.path,entry);}
   for(const record of [...pkg.files,...(field==='homepage'?[mappingProof.sourceManifest]:[])]){const entry=entries.get(record.sourcePath);if(!entry||entry.type!=='blob'||!['100644','100755'].includes(entry.mode)||entry.sha!==record.sourceGitBlobSha1)throw Error('Supplemental fresh source tree notice/blob proof mismatch.');}
  }
  for(const record of pkg.files){safeRelative(record.sourcePath);const url=httpsUrl(record.sourceUrl);if(url.hostname!=='raw.githubusercontent.com'||decodeURIComponent(url.pathname)!==repoPath+'/'+pkg.vcsRevision+'/'+record.sourcePath)throw Error('Supplemental source URL does not match exact repository revision/path.');const file=await include(record,'upstream-notice');if(record.sourceSha256!==sha256(file.bytes)||record.sourceGitBlobSha1!==gitBlob(file.bytes))throw Error('Supplemental source SHA/git blob mismatch.');target.files.push({path:file.output,sourcePath:record.sourcePath,bytes:record.bytes,sha256:record.sha256,sourceUrl:record.sourceUrl,sourceGitBlobSha1:record.sourceGitBlobSha1,provenance:'supplemental-exact-upstream-revision'});}
  covered.push({name:pkg.name,version:pkg.version,source:pkg.source});
 }
 for(const sdk of supplement.sdkComponents){
  const wrapper=supplement.packages.find(pkg=>pkg.name===sdk.boundToPackage?.name&&pkg.version===sdk.boundToPackage?.version&&pkg.checksum===sdk.boundToPackage?.checksum),binding=wrapper&&bindings.get(key(wrapper));
  if(sdk.name!=='Microsoft.Web.WebView2'||!/^\d+\.\d+\.\d+\.\d+$/.test(sdk.version)||wrapper?.name!=='webview2-com-sys'||!binding||sdk.bindingEvidence?.archiveChangelogSha256!==binding.changelogSha256||sdk.bindingEvidence?.staticLoader?.sourcePath!=='x64/WebView2LoaderStatic.lib'||sdk.bindingEvidence.staticLoader.sha256!==binding.staticLoaderSha256||!Array.isArray(sdk.files)||sdk.files.length!==1)throw Error('Supplemental SDK locked-wrapper/archive binding mismatch.');
  const changelog=path.join(binding.packageRoot,'CHANGELOG.md');await noLinks(changelog);const text=await readFile(changelog);if(sha256(text)!==binding.changelogSha256||!text.toString('utf8').includes('update WebView2 SDK to '+sdk.version))throw Error('Supplemental SDK version differs from locked archive.');
  const source=await include(sdk.sourceDocument,'sdk-source'),match=source.bytes.toString('utf8').match(/<pre class="license-file-contents custom-license-container">([\s\S]*?)<\/pre>/),url=`https://www.nuget.org/packages/Microsoft.Web.WebView2/${sdk.version}/License`;
  if(!match||sdk.sourceDocument.sourceUrl!==url)throw Error('Supplemental SDK authoritative source element mismatch.');
  const notice=await include(sdk.files[0],'sdk-notice');if(sdk.files[0].sourceUrl!==url||sdk.files[0].sourceSha256!==sha256(source.bytes)||sha256(Buffer.from(decodeHtml(match[1]),'utf8'))!==sha256(notice.bytes))throw Error('Supplemental SDK transformed notice/source mismatch.');
 }
 const coveredKeys=new Set(covered.map(key));licenses.supplemental={manifestPath:'licenses/supplemental/manifest.json',manifestSha256:sha256(bytes),scope:supplement.scope,target:supplement.target,sourceCorpusIndexSha256:supplement.corpusIndexSha256??null,windowsSelection:selection,coverage,coveredPackages:covered,unresolved:coverage.unresolved,remainingAllTargetMissingTexts:licenses.missingTexts.filter(pkg=>!coveredKeys.has(key(pkg))),sdkComponents:supplement.sdkComponents.map(sdk=>({name:sdk.name,version:sdk.version,boundToPackage:sdk.boundToPackage,sourceDocument:sdk.sourceDocument.path,files:sdk.files.map(file=>file.path)})),limitation:'Original all-target missingTexts are retained; selected upstream notices do not establish global license/third-party-notice completeness. Explicit-archive-packages scope checks only the producer-declared subset, not Windows selection completeness. Unsigned source evidence is consistency/provenance, not authentication.'};
 // Do not erase the original missing-text disclosure or upgrade its completeness claim.
 if(supplement.unresolved.length)licenses.complete=false;
 return{mapping,records,sourceRecord:await fileRecord(manifestFile,path.relative(sourceRoot,manifestFile).split(path.sep).join('/'))};
}
