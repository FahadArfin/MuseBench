import {writeFileSync,readFileSync,realpathSync,lstatSync,readdirSync,mkdirSync} from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import assert from 'node:assert/strict';
import {openControllerStorage,openControllerInspection,inventoryController,readTablePage} from '../../src/controller/storage-service.mjs';
import {createDraftStore} from '../../src/controller/code-drafts.mjs';
import {createHistoryStore} from '../../src/controller/chat-history.mjs';
import {createOutputStore} from '../../src/controller/output-artifacts.mjs';
import {createActivityInbox} from '../../src/controller/activity-inbox.mjs';
import {openMigrationFixture,CONTROLLER_TABLES,checkedFixturePath} from '../../src/migration/contracts.mjs';
import {STORE_REGISTRY} from '../../src/migration/store-registry.mjs';
import {DatabaseSync} from 'node:sqlite';

const rootDir=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../..');
const marker={schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'};
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
export const STORAGE_REPORT_SOURCES=Object.freeze([
 'AGENTS.md',
 'src/migration/contracts.mjs','src/migration/store-registry.mjs','src/migration/quiescence.mjs',
 'src/migration/storage-facade.mjs','src/migration/snapshot.mjs','src/migration/provider-journal.mjs','src/migration/stage.mjs',
 'src/migration/protection.mjs','src/controller/storage-service.mjs','src/finance/store.mjs',
 'src/controller/source-snapshots.mjs','src/controller/code-images.mjs',
 'src/work/document-store.mjs','src/work/assets.mjs','src/work/providers/index.mjs',
 'src/shared/work-documents.mjs','src/shared/work-brands.mjs','src/sites/files.mjs',
 'rust/Cargo.lock','rust/crates/musebench-core/src/storage.rs',
 'rust/crates/musebench-platform/src/storage/mod.rs',
 'rust/crates/musebench-platform/src/storage/inventory.rs',
 'rust/crates/musebench-platform/src/storage/lease.rs',
 'rust/crates/musebench-platform/src/storage/snapshot.rs',
 'rust/crates/musebench-platform/src/storage/sqlite.rs',
 'rust/crates/musebench-platform/src/protection.rs',
 'rust/crates/musebench-platform/examples/storage_profile_fixture.rs',
 'rust/crates/musebench-platform/tests/storage_compat.rs',
 'rust/crates/musebench-platform/tests/storage_lease.rs',
 'rust/crates/musebench-platform/tests/storage_profile.rs',
 'test/migration-inventory.test.mjs','test/migration-quiescence.test.mjs',
 'test/migration-snapshot.test.mjs','test/migration-stage.test.mjs',
 'test/migration-protection.test.mjs','test/finance-store.test.mjs',
 'test/work-document-store.test.mjs','test/rust-migration-storage.test.mjs',
 'scripts/rust-migration/storage-compatibility.mjs','test/storage-report-contract.test.mjs'
]);
const evidenceDirectory=path.join(rootDir,'.superpowers/sdd/2026-11-06-rust-storage-migration');
const reportGroups=Object.freeze({
 snapshot:['task-7-snapshot-regressions.txt',43],
 stage:['task-7-fix-1-stage-green.txt',76],
 protection:['task-8-fix-1-protection-green.txt',30]
});
const requiredAcceptance=Object.freeze(['P7-REAL-PROFILE','P7-LEGACY-PROTECTION','P7-BROWSER-SESSIONS','P7-EXTERNAL-OWNERS','P7-INSTALLED-CUTOVER','P7-PRODUCT-ACCEPTANCE']);
const requiredEvidence=Object.freeze([
 'task-4-compatibility.json','task-6-source-hashes.json',
 'task-7-snapshot-regressions.txt','task-7-fix-1-stage-green.txt',
 'task-7-native-green.txt','task-7-fix-1-source-hashes.json','task-8-final-green.txt',
 'task-8-fix-1-protection-green.txt','task-8-fix-1-source-hashes.json'
]);
const earlierSourceCommits=Object.freeze({
 'rust/crates/musebench-platform/tests/storage_lease.rs':'4555d61',
 'test/migration-inventory.test.mjs':'aa8be30',
 'test/migration-quiescence.test.mjs':'4806113',
 'test/rust-migration-storage.test.mjs':'4555d61'
});
const digestFile=p=>hash(readFileSync(p));
function currentNodeSQLite(){
 const db=new DatabaseSync(':memory:');
 try{return db.prepare('SELECT sqlite_version() AS v').get().v;}
 finally{db.close();}
}
function tapCounts(file,expected,evidenceRoot=evidenceDirectory){
 const output=readFileSync(path.join(evidenceRoot,file),'utf8');
 const read=name=>{
  const value=output.match(new RegExp(`^# ${name} (\\d+)$`,'m'))?.[1];
  assert.ok(value!==undefined,`${file} missing ${name} summary`);
  return Number(value);
 };
 const counts={passed:read('pass'),rejected:read('fail'),interrupted:read('cancelled')};
 assert.equal(read('tests'),expected,`${file} test count`);
 assert.deepEqual(counts,{passed:expected,rejected:0,interrupted:0},`${file} passing fixture checks`);
 assert.equal(read('skipped'),0,`${file} skipped checks`);
 return counts;
}
function deriveEvidence(evidenceRoot=evidenceDirectory){
 const compatibility=JSON.parse(readFileSync(path.join(evidenceRoot,'task-4-compatibility.json'),'utf8'));
 const nodeSQLite=currentNodeSQLite();
 assert.equal(compatibility.node,process.version,'Task 4 Node version changed');
 assert.equal(compatibility.nodeExecutableSha256,digestFile(process.execPath),'Task 4 Node executable changed');
 assert.equal(compatibility.sqliteNode,nodeSQLite,'Task 4 Node SQLite changed');
 for(const field of ['sqliteNative','rusqlite','rustToolchain'])assert.match(compatibility[field],/^\d+(?:\.\d+){1,2}$/,`Task 4 ${field} version missing`);
 const outcomes=Object.fromEntries(Object.entries(reportGroups).map(([group,[file,count]])=>[group,tapCounts(file,count,evidenceRoot)]));
 const combined=tapCounts('task-8-final-green.txt',141,evidenceRoot);
 assert.equal(combined.passed,43+76+20+2,'combined suite composition changed');
 const combinedText=readFileSync(path.join(evidenceRoot,'task-8-final-green.txt'),'utf8');
 assert.match(combinedText,/^ok 1 - encrypted atomic store reopens without plaintext bank data and failed encryption preserves prior bytes$/m,'Finance case 1 missing');
 assert.match(combinedText,/^ok 2 - unavailable protection and corrupt ciphertext fail closed without overwriting$/m,'Finance case 2 missing');
 outcomes.finance={passed:2,rejected:0,interrupted:0};
 const native=readFileSync(path.join(evidenceRoot,'task-7-native-green.txt'),'utf8').match(/test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored;/);
 assert.ok(native,'native profile result missing');
 outcomes.nativeProfile={passed:Number(native[1]),rejected:Number(native[2]),interrupted:0};
 assert.deepEqual(outcomes.nativeProfile,{passed:6,rejected:0,interrupted:0},'native profile result changed');
 return {outcomes,runtime:{nodeVersion:process.version,nodeExecutableSha256:digestFile(process.execPath),platform:process.platform,arch:process.arch,nodeSQLite,nativeSQLite:compatibility.sqliteNative,rusqlite:compatibility.rusqlite,rustToolchain:compatibility.rustToolchain}};
}
function exactCoverage(actual,expected,key,label){
 assert.ok(Array.isArray(actual),`${label} coverage is required`);
 const found=actual.map(row=>row?.[key]);
 assert.equal(new Set(found).size,found.length,`${label} coverage has duplicates`);
 assert.deepEqual([...found].sort(),[...expected].sort(),`${label} coverage is incomplete`);
 assert.ok(actual.every(row=>typeof row.qualification==='string'&&row.qualification.length>0),`${label} qualification is required`);
}
export function validateStorageReport(report,{evidenceRoot=evidenceDirectory,artifactRoot=rootDir}={}){
 assert.equal(report?.schemaVersion,1,'report schema must be 1');
 assert.equal(report.status,'fixture-evidence-only');
 assert.equal(report.scope?.kind,'disposable-fixtures');
 assert.equal(report.scope?.liveVerified,false,'synthetic live verification is forbidden');
 assert.equal(report.liveVerified,undefined,'synthetic live verification is forbidden');
 assert.equal(report.scope?.cutoverEligible,false,'fixture report cannot authorize cutover');
 assert.equal(report.aggregateAcceptance,'not-evaluated','partial coverage cannot infer aggregate acceptance');
 assert.ok(Array.isArray(report.receiptBindings),'receipt bindings must be explicit');
 for(const binding of report.receiptBindings){
  assert.equal(binding.fixtureOnly,true,'report receipts must be fixture-only');
  assert.match(binding.snapshotManifestSha256,/^[a-f0-9]{64}$/,'snapshot manifest hash required');
  assert.equal(binding.stageManifestSha256,binding.snapshotManifestSha256,'manifest hash mismatch between snapshot and stage');
 }
 exactCoverage(report.coverage?.stores,STORE_REGISTRY.map(s=>s.storeId),'storeId','store');
 exactCoverage(report.coverage?.tables,CONTROLLER_TABLES,'table','table');
 assert.deepEqual(Object.keys(report.sources??{}).sort(),[...STORAGE_REPORT_SOURCES].sort(),'source coverage is incomplete');
 for(const source of STORAGE_REPORT_SOURCES)assert.equal(report.sources[source],digestFile(path.join(rootDir,source)),`source hash mismatch: ${source}`);
 assert.ok(Array.isArray(report.evidence)&&report.evidence.length>0,'evidence is required');
 assert.deepEqual(report.evidence.map(item=>item.path).sort(),[...requiredEvidence].sort(),'evidence coverage is incomplete');
 const seen=new Set();
 for(const item of report.evidence){
  assert.ok(typeof item.path==='string'&&/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/.test(item.path),'unsafe evidence path');
  assert.ok(!seen.has(item.path),'duplicate evidence');seen.add(item.path);
  assert.equal(item.sha256,digestFile(path.join(evidenceRoot,item.path)),`evidence hash mismatch: ${item.path}`);
 }
 assert.deepEqual(report.buildArtifacts?.map(item=>item.path),['rust/target/debug/examples/storage_profile_fixture.exe'],'native build artifact is required');
 const helper=report.buildArtifacts[0];
 assert.equal(helper.sha256,digestFile(path.join(artifactRoot,helper.path)),'native build artifact hash mismatch');
 assert.equal(report.runtime?.nativeHelperSha256,helper.sha256,'native helper runtime hash mismatch');
 for(const [name,outcome] of Object.entries(report.checkOutcomes??{})){
  assert.ok(['snapshot','stage','protection','finance','nativeProfile'].includes(name),'unknown check group');
  for(const field of ['passed','rejected','interrupted'])assert.ok(Number.isSafeInteger(outcome?.[field])&&outcome[field]>=0,`invalid ${name} ${field}`);
 }
 for(const group of ['snapshot','stage','protection','finance','nativeProfile'])assert.ok(report.checkOutcomes?.[group]?.passed>0,`missing ${group} checks`);
 const derived=deriveEvidence(evidenceRoot);
 assert.deepEqual(report.checkOutcomes,derived.outcomes,'outcome mismatch with bound evidence');
 assert.ok(Array.isArray(report.retainedAdapters)&&report.retainedAdapters.length>0,'retained adapters are required');
 assert.ok(Array.isArray(report.unresolvedAcceptanceIds)&&requiredAcceptance.every(id=>report.unresolvedAcceptanceIds.includes(id)),'unresolved acceptance IDs are required');
 for(const field of [...Object.keys(derived.runtime),'nativeHelperSha256']){
  assert.ok(typeof report.runtime?.[field]==='string'&&report.runtime[field].length>0,`runtime ${field} is required`);
  if(field!=='nativeHelperSha256')assert.equal(report.runtime[field],derived.runtime[field],`runtime ${field} mismatch with bound evidence`);
 }
 return true;
}
function buildStorageReport(){
 const previous=JSON.parse(readFileSync(path.join(evidenceDirectory,'task-8-fix-1-source-hashes.json'),'utf8'));
 const stagePrevious=JSON.parse(readFileSync(path.join(evidenceDirectory,'task-7-fix-1-source-hashes.json'),'utf8'));
 const snapshotPrevious=JSON.parse(readFileSync(path.join(evidenceDirectory,'task-6-source-hashes.json'),'utf8'));
 const compatibility=JSON.parse(readFileSync(path.join(evidenceDirectory,'task-4-compatibility.json'),'utf8'));
 // Retained source-bound checks are reusable only while their inputs match.
 for(const source of STORAGE_REPORT_SOURCES){
  if(source==='scripts/rust-migration/storage-compatibility.mjs'||source==='test/storage-report-contract.test.mjs')continue;
  let expected=previous.sha256[source]??stagePrevious.sha256[source]??snapshotPrevious.sources?.[source]??compatibility.sources?.[source];
  if(!expected&&earlierSourceCommits[source]){
   const committed=spawnSync('git',['show',`${earlierSourceCommits[source]}:${source}`],{cwd:rootDir,maxBuffer:16*1024*1024});
   assert.equal(committed.status,0,`retained commit unavailable: ${source}`);
   expected=hash(committed.stdout);
  }
  assert.ok(expected,`no retained source binding: ${source}`);
  assert.equal(digestFile(path.join(rootDir,source)),expected,`retained input changed: ${source}`);
 }
 const helper='rust/target/debug/examples/storage_profile_fixture.exe';
 assert.equal(digestFile(path.join(rootDir,helper)),previous.helperSha256,'native helper changed');
 const derived=deriveEvidence();
 const nativeWrite=new Set(['code_drafts']);
 const report={
  schemaVersion:1,status:'fixture-evidence-only',
  scope:{kind:'disposable-fixtures',liveVerified:false,cutoverEligible:false},
  runtime:{...derived.runtime,nativeHelperSha256:digestFile(path.join(rootDir,helper))},
  sources:Object.fromEntries(STORAGE_REPORT_SOURCES.map(source=>[source,digestFile(path.join(rootDir,source))])),
  evidence:requiredEvidence.map(file=>({path:file,sha256:digestFile(path.join(evidenceDirectory,file))})),
  buildArtifacts:[{path:helper,sha256:digestFile(path.join(rootDir,helper))}],
  receiptBindings:[], // Historical TAP logs do not expose a reusable raw receipt; do not invent one.
  coverage:{
   stores:STORE_REGISTRY.map(s=>({storeId:s.storeId,kind:s.kind,qualification:s.kind==='encrypted'?'opaque-preserved-protection-preparation-only':s.kind==='external'?'external-reference-only':s.kind==='ephemeral'?'regenerate':s.storeId==='work-journals'?'terminal-provider-fixture-only-reserved-unqualified':'fixture-snapshot-or-retained-adapter'})),
   tables:CONTROLLER_TABLES.map(table=>({table,qualification:nativeWrite.has(table)?'fixture-native-draft-CAS':'controller-allowlisted-inventory-or-retained-adapter'}))
  },
  checkOutcomes:derived.outcomes,
  retainedAdapters:['Electron controller and non-draft Node writes','Work document and journal services','Finance Electron safeStorage and serialized writer','Chromium browser sessions','Sites and Spaces services','Muse CLI external state'],
  unresolvedAcceptanceIds:[...requiredAcceptance],aggregateAcceptance:'not-evaluated',
  evidenceQualification:'Synthetic snapshot, stage and protected preparation are distinct. Protected preparation and cold recovery cannot promote. No installed profile, real legacy decryption, browser session transfer, external owner cooperation or product acceptance was run.'
 };
 validateStorageReport(report);
 return report;
}
function inspect(root){
 const owner=openControllerInspection(openMigrationFixture(root),{storeId:'controller'});
 try {
  const inventory=inventoryController(owner),tables={};
  for(const table of CONTROLLER_TABLES){
   if(!inventory.tables.some(t=>t.name===table))continue;
   const rows=[];let cursor=null;
   do{const page=readTablePage(owner,{table,cursor,limit:2});rows.push(...page.rows);cursor=page.nextCursor;}while(cursor!==null);
   tables[table]=rows;
  }
  return {inventory,tables};
 }finally{owner.close();}
}
function create(root){
 const relative=path.relative(realpathSync(os.tmpdir()),realpathSync(root));
 assert.ok(relative&&!relative.startsWith('..')&&!path.isAbsolute(relative));
 assert.ok(path.basename(root).startsWith('musebench-storage-compat-'));
 assert.ok(lstatSync(root).isDirectory()&&!lstatSync(root).isSymbolicLink());
 assert.deepEqual(readdirSync(root),[],'creation requires a fresh empty synthetic directory');
 writeFileSync(path.join(root,'migration-fixture.json'),JSON.stringify(marker));
 const owner=openControllerStorage({dataDir:root}),db=owner.connection;
 try{
  createDraftStore(db,{'legacy':{text:'import once'}});
  createHistoryStore(db);
  createOutputStore(db);createActivityInbox(db);
  db.exec(`INSERT INTO projects(rowid,id,json) VALUES(7,'α',' {"z":2,"a":1} '),(999,'β','malformed JSON preserved');
   INSERT INTO captured_outputs(task_id,id,label,body,received,source_truncated,status) VALUES('task','out','label',x'00ff80',9007199254740993,3.25,'complete');
   INSERT INTO activity_inbox VALUES('event','task','code','source','completed','2026-11-06',NULL);
   INSERT INTO chat_history(seq,task_id,message_id,role,text,metadata) VALUES(7,'task','msg','user','hello',' {"raw":true} ');
   INSERT INTO history_terms VALUES('task','hello','msg'); INSERT INTO history_images VALUES('task','msg','img');
   UPDATE sqlite_sequence SET seq=77 WHERE name='chat_history';`);
  db.prepare('INSERT INTO code_drafts VALUES(?,?)').run('draft:α',' {"text":"old","keep":null} ');
  db.prepare('INSERT INTO code_drafts VALUES(?,?)').run('corrupt:preserve','{broken JSON');
  assert.throws(()=>db.prepare('INSERT INTO code_drafts VALUES(?,?)').run('draft:α','{}'));
  // A nested JS draft savepoint must respect an outer controller rollback.
  db.exec('BEGIN');createDraftStore(db).sync({'temporary':{text:'rollback'}});db.exec('ROLLBACK');
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get('draft:α').json,' {"text":"old","keep":null} ');
  assert.equal(db.prepare('SELECT count(*) AS n FROM code_drafts WHERE draft_key=?').get('temporary').n,0);
 }finally{owner.close();} // Node must release its real connection before Rust opens.
 return inspect(root);
}
function verify(root,owned){
 if(owned.startsWith('\\\\?\\'))owned=owned.slice(4);
 const before=inspect(root);
 const relative=path.relative(root,owned);
 assert.ok(relative.startsWith(`stages${path.sep}`)&&path.basename(owned)==='musebench.sqlite');
 checkedFixturePath(root,relative);
 // The Rust API issues this path itself; it is never accepted as native authority.
 const ownedRoot=path.dirname(owned);writeFileSync(path.join(ownedRoot,'migration-fixture.json'),JSON.stringify(marker));
 const after=inspect(ownedRoot);
 assert.equal(after.inventory.ddlFingerprint,before.inventory.ddlFingerprint);
 for(const [table,rows] of Object.entries(before.tables))if(table!=='code_drafts')assert.deepEqual(after.tables[table],rows);
 const unchanged=rows=>rows.filter(r=>r.values[0].value!=='draft:α');
 assert.deepEqual(unchanged(after.tables.code_drafts),unchanged(before.tables.code_drafts));
 const owner=openControllerStorage({dataDir:ownedRoot}),db=owner.connection;
 try{
  const drafts=createDraftStore(db,{'should-not-import':{}});
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get('draft:α').json,'{"text":"native","emoji":"🦀"}');
  // Actual retained reader rejects malformed JSON without resetting raw records.
  assert.throws(()=>drafts.read());
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get('corrupt:preserve').json,'{broken JSON');
  db.prepare('DELETE FROM code_drafts WHERE draft_key=?').run('corrupt:preserve');
  assert.deepEqual(drafts.read()['draft:α'],{text:'native',emoji:'🦀'});
  assert.deepEqual(drafts.read().legacy,{text:'import once'});
  assert.equal(drafts.read()['should-not-import'],undefined);
  assert.equal(db.prepare('SELECT seq FROM sqlite_sequence WHERE name=?').get('chat_history').seq,77);
  db.exec("DELETE FROM chat_history WHERE task_id='task'");
  assert.equal(db.prepare('SELECT count(*) AS n FROM history_terms').get().n,0);
  assert.equal(db.prepare('SELECT count(*) AS n FROM history_images').get().n,0);
  db.exec("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('task','next','user','next','{}')");
  assert.equal(db.prepare('SELECT seq FROM chat_history').get().seq,78);
 }finally{owner.close();}
 return {unchanged:true,triggerPreserved:true,node:process.version,sqlite:new DatabaseSync(':memory:').prepare('SELECT sqlite_version() AS v').get().v};
}

function snapshotChecks(){
 const snapshots=spawnSync(process.execPath,['--test','test/migration-snapshot.test.mjs'],{cwd:rootDir,encoding:'utf8',maxBuffer:1024*1024});
 assert.equal(snapshots.status,0,snapshots.stdout+'\n'+snapshots.stderr);
 const helper=`rust/target/debug/examples/storage_profile_fixture${process.platform==='win32'?'.exe':''}`;
 return {scope:'known-quiescent disposable whole-profile fixtures only',variants:['old-controller','current-work-history-nested-spaces','actual-source-recovery-journal','corrupt-refused-and-preserved','large-64MiB'],nativeHelperSha256:hash(readFileSync(path.join(rootDir,helper))),checks:snapshots.stdout.split(/\r?\n/).filter(line=>/^# (tests|pass|fail|duration_ms) /.test(line)),sourceHashes:Object.fromEntries(['src/migration/snapshot.mjs','src/migration/provider-journal.mjs','src/work/providers/index.mjs','src/work/assets.mjs','src/migration/storage-facade.mjs','src/migration/store-registry.mjs','src/migration/quiescence.mjs','test/migration-snapshot.test.mjs','rust/crates/musebench-platform/src/storage/snapshot.rs','rust/crates/musebench-platform/src/storage/inventory.rs','rust/crates/musebench-platform/src/storage/mod.rs','rust/crates/musebench-platform/examples/storage_profile_fixture.rs','rust/crates/musebench-platform/tests/storage_profile.rs','scripts/rust-migration/storage-compatibility.mjs'].map(s=>[s,hash(readFileSync(path.join(rootDir,s)))])),pending:['installed/live profiles','reserved Work/provider journals','encrypted store decryption/format qualification','cross-platform native handle qualification']};
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url)){
const [mode,root,extra]=process.argv.slice(2);
if(mode==='--create')console.log(JSON.stringify(create(path.resolve(root))));
else if(mode==='--verify')console.log(JSON.stringify(verify(path.resolve(root),path.resolve(extra))));
else if(mode==='--probe-owned'){
 const base=path.resolve(root);openMigrationFixture(base);
 const owned=extra.startsWith('\\\\?\\')?extra.slice(4):extra;
 const relative=path.relative(base,owned);assert.ok(relative.startsWith(`stages${path.sep}`));
 let db;try{db=new DatabaseSync(checkedFixturePath(base,relative),{readOnly:true});db.prepare('SELECT count(*) FROM code_drafts').get();console.log(JSON.stringify({busy:false}));}
 catch(error){assert.equal(error.errcode,5);console.log(JSON.stringify({busy:true}));}
 finally{db?.close();}
}
else if(mode==='--unknown'){
 openMigrationFixture(path.resolve(root));const db=new DatabaseSync(checkedFixturePath(path.resolve(root),'musebench.sqlite'));
 try{db.exec('CREATE TABLE unknown_required(id TEXT)');}finally{db.close();}console.log('{}');
}else if(mode==='--snapshot-only'){
 // Reobserve the real prebuilt native helper after JS-only changes. This mode
 // explicitly does not rerun or claim fresh native compilation/CAS evidence.
 console.log(JSON.stringify({schemaVersion:1,status:'fixture-snapshot-checks-passed',nativeCompilationRerun:false,profileSnapshot:snapshotChecks()},null,2));
}else if(mode==='--fixture-only'){
 const cargo=process.env.CARGO??path.join(os.homedir(),'.cargo','bin','cargo.exe');
 const result=spawnSync(cargo,['+1.101.0','test','--locked','-p','musebench-platform','--test','storage_compat','--test','storage_lease','--test','storage_profile','--','--nocapture'],{cwd:path.join(rootDir,'rust'),encoding:'utf8',maxBuffer:1024*1024});
 if(result.status!==0){process.stderr.write(result.stderr??'');process.stderr.write(result.stdout??'');process.exitCode=1;}
 else {
  const build=spawnSync(cargo,['+1.101.0','build','--locked','-p','musebench-platform','--example','storage_profile_fixture'],{cwd:path.join(rootDir,'rust'),encoding:'utf8',maxBuffer:1024*1024});
  assert.equal(build.status,0,build.stderr);
  const snapshots=snapshotChecks();
  const sources=['src/controller/storage-service.mjs','src/controller/code-drafts.mjs','src/controller/chat-history.mjs','src/controller/output-artifacts.mjs','src/controller/activity-inbox.mjs','rust/Cargo.lock','rust/crates/musebench-platform/src/storage/sqlite.rs','rust/crates/musebench-platform/src/storage/inventory.rs','rust/crates/musebench-platform/src/storage/snapshot.rs','rust/crates/musebench-platform/tests/storage_compat.rs', 'scripts/rust-migration/storage-compatibility.mjs'];
  const report={schemaVersion:1,status:'fixture-only-compatible',scope:'controller draft CAS only',node:process.version,platform:process.platform,arch:process.arch,sqliteNode:new DatabaseSync(':memory:').prepare('SELECT sqlite_version() AS v').get().v,rusqlite:'0.41.1',features:['bundled','backup'],requirements:['online backup with committed WAL','sparse rowids','AUTOINCREMENT','delete triggers','savepoints','ON CONFLICT DO UPDATE','bound raw TEXT CAS','i64/BLOB/NULL/finite real preservation'],retainedNodeOperations:['all non-draft controller writes','controller initialization','legacy draft import','all unported stores'],pendingStores:STORE_REGISTRY.filter(s=>s.storeId!=='controller').map(s=>s.storeId),sources:Object.fromEntries(sources.map(s=>[s,hash(readFileSync(path.join(rootDir,s)))])),checks:result.stdout.trim().split(/\r?\n/).filter(s=>s.startsWith('test result:'))};
  report.sqliteNative=result.stdout.match(/STORAGE_NATIVE_SQLITE=([0-9.]+)/)?.[1];assert.ok(report.sqliteNative,'actual native SQLite version required');
  report.nativeTestExecutableSha256=result.stdout.match(/STORAGE_NATIVE_TEST_SHA256=([a-f0-9]{64})/)?.[1];assert.ok(report.nativeTestExecutableSha256);
  report.nodeExecutableSha256=hash(readFileSync(process.execPath));report.rustToolchain='1.101.0';
  report.profileSnapshot=snapshots;
  assert.ok(Buffer.byteLength(JSON.stringify(report))<16384);console.log(JSON.stringify(report,null,2));
 }
}else if(mode==='--report-current'){
 const output=path.join(rootDir,'artifacts/rust-migration-continuation/storage/storage-compatibility.json');
 const report=buildStorageReport();mkdirSync(path.dirname(output),{recursive:true});
 writeFileSync(output,JSON.stringify(report,null,2)+'\n');
 console.log(JSON.stringify({path:path.relative(rootDir,output),sha256:digestFile(output),checkOutcomes:report.checkOutcomes}));
}else if(mode==='--validate-report'){
 validateStorageReport(JSON.parse(readFileSync(path.resolve(root),'utf8')));
 console.log('storage report contract passed');
}else{throw new Error('Expected --fixture-only, --snapshot-only, --report-current, --validate-report or private fixture harness mode');}
}
