import { reviewedSeahashNotice } from './rust-pilot-seahash-notice.mjs';
import { reviewedSimdNotice } from './rust-pilot-simd-notice.mjs';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { mkdir, readFile, writeFile, lstat } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertSupplementalCoverage, selectedMissingPackagesFromCorpus } from './rust-pilot-license-coverage.mjs';
import { reviewedGitHubTransfer, retrieveReviewedGitHubTransfer, validateGitHubTransferEvidence } from './rust-pilot-supplemental.mjs';

// This supplements omitted repository-root notices, never changes registry or package files.
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TARGET = 'x86_64-pc-windows-msvc';
const DEFAULT_OUTPUT = path.join(ROOT, 'artifacts/rust-migration/supplemental-licenses');
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const gitBlob = bytes => createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');
const json = value => JSON.stringify(value, null, 2) + '\n';
const safe = value => {
  if (typeof value !== 'string' || !value || value.includes('\\') || value.split('/').some(x => !x || x === '.' || x === '..') || path.isAbsolute(value)) throw Error('Unsafe supplemental relative path.');
  return value;
};
const argument = name => { const index = process.argv.indexOf(name); return index === -1 ? undefined : process.argv[index + 1]; };
const discoverRemaining = process.argv.includes('--discover-remaining');
const output = path.resolve(argument('--output') ?? (discoverRemaining ? path.join(ROOT, 'artifacts/rust-migration/supplemental-license-discovery') : DEFAULT_OUTPUT));
const verify = process.argv.includes('--verify');
const bindInventoryOnly = process.argv.includes('--bind-inventory-only');
const cargo = process.env.CARGO ?? (process.platform === 'win32' ? path.join(os.homedir(), '.cargo/bin/cargo.exe') : 'cargo');
const trees = new Map();
const responses = new Map();
// These earlier successful retrieval manifests are immutable, reviewed source
// snapshots. Their package identities must still match the current locked archive.
const REVIEWED_SNAPSHOTS = [
  { id: 'anes-exact-transfer-20261115', directory: 'docs/validation/rust-gpui/licenses/evidence/anes-0.1.6', sha256: '40bc8e1bd339d079378d11cd55fa01c53f91a2a5d7f41771d99ea53a3bdc9f75', only: 'anes@0.1.6' },
  { id: 'initial-pinned-notices', directory: 'artifacts/rust-migration/supplemental-licenses', sha256: '7db73c1f888bb1c6a1364a103de8e8afc7dd06a9350d0899ce9f94b325172c08' },
  { id: 'remaining-source-discovery', directory: 'artifacts/rust-migration/supplemental-license-discovery', sha256: 'e5b0281fdf4e3bf6897eee837c0eadabfaadd7e8e8a2282c536e5baff0f0e243' },
];
const REMAINING_KEYS = ['mac@0.1.1', 'seahash@4.1.0', 'simd_helpers@0.1.0', 'zune-core@0.4.12', 'zune-inflate@0.2.54'];
const DISCOVERY_INVENTORY = 'remaining-windows-five-v1';

async function noLink(file) {
  const relative = path.relative(path.parse(file).root, file);
  let current = path.parse(file).root;
  for (const part of relative.split(path.sep)) {
    current = path.join(current, part);
    try { if ((await lstat(current)).isSymbolicLink()) throw Error('Supplemental path contains a link.'); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
}

async function get(url) {
  if (responses.has(url)) return responses.get(url);
  const u = new URL(url);
  if (u.protocol !== 'https:' || !['api.github.com', 'raw.githubusercontent.com', 'www.nuget.org', 'gitlab.redox-os.org'].includes(u.hostname)) throw Error('Source host is not allowlisted.');
  const response = await fetch(url, { headers: { 'User-Agent': 'MuseBench-P1-license-provenance' }, redirect: 'error', signal: AbortSignal.timeout(u.hostname === 'gitlab.redox-os.org' ? 3000 : 30000) });
  if (!response.ok) throw Error(`Authoritative retrieval HTTP ${response.status}.`);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (bytes.length > 6 * 1024 * 1024) throw Error('Source response exceeds bounded size.');
  responses.set(url, bytes);
  return bytes;
}

async function put(relative, bytes) {
  safe(relative);
  const file = path.join(output, relative);
  await noLink(file);
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, bytes);
  return { path: relative, bytes: bytes.length, sha256: hash(bytes) };
}

function lockPackages(text) {
  return text.split(/^\[\[package\]\]\s*$/m).slice(1).map(block => {
    const field = name => block.match(new RegExp(`^${name} = "([^"]+)"`, 'm'))?.[1];
    return { name: field('name'), version: field('version'), source: field('source'), checksum: field('checksum') };
  });
}

function selectedIdentities(metadata, lock) {
  return metadata.packages.map(pkg => {
    const identity = lock.find(item => item.name === pkg.name && item.version === pkg.version && item.source === (pkg.source ?? undefined));
    if (!identity) throw Error('Selected Cargo package lacks current lock identity.');
    return { name: pkg.name, version: pkg.version, source: pkg.source ?? 'workspace', checksum: identity.checksum ?? null };
  });
}

async function coverageContext(manifest, metadata, lock) {
  const selected = selectedIdentities(metadata, lock);
  if (manifest.scope === 'remaining-selected-windows-source-discovery') {
    if (manifest.corpusIndexSha256 !== null || manifest.inventory?.kind !== 'reviewed-discovery' || manifest.inventory.id !== DISCOVERY_INVENTORY) throw Error('Supplemental discovery inventory binding mismatch.');
    const expectedPackages = REMAINING_KEYS.map(key => selected.find(pkg => `${pkg.name}@${pkg.version}` === key));
    if (expectedPackages.some(pkg => !pkg)) throw Error('Reviewed discovery package identity is absent from selected Windows graph.');
    return { expectedPackages, expectedSdkComponents: [], scope: manifest.scope };
  }
  if (manifest.scope !== 'missing-selected-windows-metadata' || manifest.inventory?.kind !== 'bound-corpus' || manifest.inventory.sha256 !== manifest.corpusIndexSha256) throw Error('Supplemental authoritative corpus inventory binding missing or unsupported.');
  const embeddedFile = path.join(output, safe(manifest.inventory.path)); await noLink(embeddedFile);
  const embedded = await readFile(embeddedFile);
  const source = argument('--corpus-index') ? path.resolve(argument('--corpus-index')) : path.join(ROOT, safe(manifest.inventory.sourcePath));
  const relative = path.relative(output, source);
  if (!relative.startsWith('..' + path.sep) && relative !== '..' && !path.isAbsolute(relative)) throw Error('Supplemental authoritative corpus must be independent of checked output.');
  await noLink(source); const authoritative = await readFile(source);
  if (!Number.isSafeInteger(manifest.inventory.bytes) || manifest.inventory.bytes !== embedded.length || hash(embedded) !== manifest.corpusIndexSha256 || hash(authoritative) !== manifest.corpusIndexSha256) throw Error('Supplemental corpus content differs from bound authoritative inventory.');
  const expectedPackages = selectedMissingPackagesFromCorpus(JSON.parse(authoritative), { lockSha256: manifest.lockSha256, selectedPackages: selected });
  const wrapper = selected.find(pkg => pkg.name === 'webview2-com-sys');
  if (wrapper && wrapper.version !== '0.38.2') throw Error('Selected WebView2 SDK version needs new provenance inventory.');
  return { expectedPackages, expectedSdkComponents: wrapper ? [{ name: 'Microsoft.Web.WebView2', version: '1.0.3650.58' }] : [], scope: manifest.scope };
}

async function bindInventory(manifest, indexFile) {
  if (manifest.scope === 'remaining-selected-windows-source-discovery') {
    manifest.inventory = { kind: 'reviewed-discovery', id: DISCOVERY_INVENTORY };
    return;
  }
  const relative = path.relative(ROOT, indexFile).split(path.sep).join('/'); safe(relative);
  const bytes = await readFile(indexFile);
  if (hash(bytes) !== manifest.corpusIndexSha256) throw Error('Cannot bind a corpus different from recorded source inventory.');
  const record = await put('inventory/corpus.json', bytes);
  manifest.inventory = { kind: 'bound-corpus', path: record.path, bytes: record.bytes, sha256: record.sha256, sourcePath: relative };
}

function fromArchive(archive, member, maxBuffer = 6 * 1024 * 1024) {
  return execFileSync('tar', ['-xOf', archive, member], { maxBuffer, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
}

async function binding(pkg, lock, cacheRoot) {
  const entry = lock.find(x => x.name === pkg.name && x.version === pkg.version && x.source === pkg.source);
  if (!entry?.checksum || !pkg.source?.startsWith('registry+')) throw Error('Package lacks exact registry lock binding.');
  const dir = path.dirname(pkg.manifest_path);
  const registry = path.basename(path.dirname(dir));
  const archive = path.join(cacheRoot, registry, `${pkg.name}-${pkg.version}.crate`);
  const archiveSha256 = hash(await readFile(archive));
  if (archiveSha256 !== entry.checksum) throw Error('Registry archive does not match Cargo.lock.');
  const prefix = `${pkg.name}-${pkg.version}`;
  const manifest = fromArchive(archive, `${prefix}/Cargo.toml`);
  if (hash(manifest) !== hash(await readFile(pkg.manifest_path))) throw Error('Cached manifest differs from locked archive.');
  const base = { name: pkg.name, version: pkg.version, source: pkg.source, checksum: entry.checksum, archiveSha256, declaredLicense: pkg.license, registryManifestSha256: hash(manifest), repository: pkg.repository, homepage: pkg.homepage, files: [] };
  try { base.originalManifestSha256 = hash(fromArchive(archive, `${prefix}/Cargo.toml.orig`)); } catch { /* Older archives need not contain an original manifest. */ }
  let vcsBytes;
  try { vcsBytes = fromArchive(archive, `${prefix}/.cargo_vcs_info.json`); }
  catch { return { ...base, unresolvedReason: 'Locked archive has no .cargo_vcs_info.json; no unrelated tag or latest revision substituted.' }; }
  if (hash(vcsBytes) !== hash(await readFile(path.join(dir, '.cargo_vcs_info.json')))) throw Error('Cached VCS metadata differs from locked archive.');
  const vcs = JSON.parse(vcsBytes);
  if (!/^[a-f0-9]{40}$/.test(vcs.git?.sha1)) throw Error('Archive VCS revision is not exact.');
  if (vcs.git.dirty) throw Error('Archive VCS source was dirty; requires separate provenance review.');
  return { ...base, vcsRevision: vcs.git.sha1, vcsPath: vcs.path_in_vcs ?? '', vcsMetadataSha256: hash(vcsBytes) };
}

async function repositoryNotices(record) {
  const declaredUrl = record.repository ?? record.homepage;
  const match = declaredUrl?.match(/^https:\/\/github\.com\/([^/]+)\/([^/#?]+)/i);
  if (!match) throw Error('No authoritative GitHub repository mapping in locked package metadata; direct source mapping remains unresolved.');
  const repo = `${match[1]}/${match[2].replace(/\.git$/, '')}`;
  const field = record.repository ? 'repository' : 'homepage';
  record.repository = `https://github.com/${repo}`;
  record.repositoryMapping = { field, declaredUrl, archiveManifestSha256: record.registryManifestSha256 };
  if (field === 'homepage') {
    if (!record.originalManifestSha256) throw Error('Homepage mapping lacks an archived original manifest.');
    const sourcePath = `${record.vcsPath ? record.vcsPath + '/' : ''}Cargo.toml`;
    const sourceUrl = `https://raw.githubusercontent.com/${repo}/${record.vcsRevision}/${sourcePath}`;
    const bytes = await get(sourceUrl);
    if (hash(bytes) !== record.originalManifestSha256) throw Error('Homepage repository source manifest differs from locked archive original.');
    record.repositoryMapping.sourceManifest = { sourcePath, sourceUrl, bytes: bytes.length, sha256: hash(bytes), sourceGitBlobSha1: gitBlob(bytes), archiveSourcePath: 'Cargo.toml.orig' };
  }
  const treeUrl = `https://api.github.com/repos/${repo}/git/trees/${record.vcsRevision}?recursive=1`;
  if (!trees.has(treeUrl)) {
    const transfer = reviewedGitHubTransfer(record) ? await retrieveReviewedGitHubTransfer(record) : null;
    const bytes = transfer?.bytes ?? await get(treeUrl);
    const tree = JSON.parse(bytes);
    if (tree.truncated || !Array.isArray(tree.tree)) throw Error('Pinned source tree is truncated or invalid.');
    trees.set(treeUrl, { ...tree, responseSha256: hash(bytes), responseBytes: bytes, transfer });
  }
  const tree = trees.get(treeUrl);
  const ancestors = new Set(['']);
  const parts = record.vcsPath.split('/').filter(Boolean);
  for (let i = 1; i <= parts.length; i++) ancestors.add(parts.slice(0, i).join('/'));
  const candidates = tree.tree.filter(item => item.type === 'blob' && ancestors.has(path.posix.dirname(item.path) === '.' ? '' : path.posix.dirname(item.path)) && /^(?:LICENSE|LICENCE|COPYING|COPYRIGHT|NOTICE)(?:[._-].*)?$/i.test(path.posix.basename(item.path)) && !/^LICENSE-DOCS/i.test(path.posix.basename(item.path))).sort((a, b) => a.path.localeCompare(b.path, 'en'));
  record.sourceTree = { url: treeUrl, gitTreeSha1: tree.sha, responseSha256: tree.responseSha256 };
  if (!candidates.length) {
    record.sourceInvestigation = { searchedAncestorDirectories: [...ancestors].sort(), rootPaths: tree.tree.filter(item => !item.path.includes('/')).map(item => item.path).sort(), result: 'Exact source tree has no conventional package-root/ancestor notice; SPDX declaration is not a full text.' };
    throw Error('No applicable conventional notice at repository root or package ancestor; no license template substituted.');
  }
  record.sourceTree.response = await put(`provenance/source-trees/${hash(Buffer.from(treeUrl))}.json`, tree.responseBytes);
  if (tree.transfer) {
    for (const file of tree.transfer.files) await put(file.record.path, file.bytes);
    record.sourceTree.retrieval = tree.transfer.retrieval;
  }
  for (const item of candidates) {
    safe(item.path);
    const sourceUrl = `https://raw.githubusercontent.com/${repo}/${record.vcsRevision}/${item.path}`;
    const bytes = await get(sourceUrl);
    if (gitBlob(bytes) !== item.sha) throw Error('Fetched license bytes do not match pinned repository git blob.');
    const file = await put(`cargo/${record.name}-${record.version}/${item.path}`, bytes);
    record.files.push({ ...file, sourcePath: item.path, sourceUrl, sourceSha256: file.sha256, sourceGitBlobSha1: item.sha });
  }
  record.status = 'collected-exact-revision-notices';
}

async function reuseReviewedSource(record) {
  for (const snapshot of REVIEWED_SNAPSHOTS) {
    if (snapshot.only && snapshot.only !== `${record.name}@${record.version}`) continue;
    const directory = path.join(ROOT, snapshot.directory);
    let manifestBytes;
    try { await noLink(path.join(directory, 'manifest.json')); manifestBytes = await readFile(path.join(directory, 'manifest.json')); }
    catch (error) { if (error.code === 'ENOENT') continue; throw error; }
    if (hash(manifestBytes) !== snapshot.sha256) continue; // Modified evidence never becomes a silent fallback.
    const manifest = JSON.parse(manifestBytes);
    const previous = manifest.packages.find(pkg => pkg.name === record.name && pkg.version === record.version && pkg.source === record.source && pkg.checksum === record.checksum);
    if (!previous || previous.archiveSha256 !== record.archiveSha256 || previous.registryManifestSha256 !== record.registryManifestSha256 || previous.vcsMetadataSha256 !== record.vcsMetadataSha256 || previous.vcsRevision !== record.vcsRevision) continue;
    const sourceReuse = { snapshotId: snapshot.id, manifestSha256: snapshot.sha256, snapshotLockSha256: manifest.lockSha256, packageArchiveSha256: record.archiveSha256 };
    if (!previous.files.length) {
      if (!previous.sourceInvestigation) continue;
      record.sourceInvestigation = previous.sourceInvestigation;
      if (previous.sourceTree) record.sourceTree = previous.sourceTree;
      record.sourceReuse = sourceReuse;
      record.reusedUnresolvedReason = previous.reason;
      return true;
    }
    if (previous.status !== 'collected-exact-revision-notices') continue;
    const declaredUrl = record.repository ?? record.homepage;
    const match = declaredUrl?.match(/^https:\/\/github\.com\/([^/]+)\/([^/#?]+)/i);
    if (!match) continue;
    const repo = `${match[1]}/${match[2].replace(/\.git$/, '')}`;
    const field = record.repository ? 'repository' : 'homepage';
    const repositoryMapping = { field, declaredUrl, archiveManifestSha256: record.registryManifestSha256 };
    if (field === 'homepage') {
      const source = previous.repositoryMapping?.sourceManifest;
      const sourcePath = `${record.vcsPath ? record.vcsPath + '/' : ''}Cargo.toml`;
      if (!source || source.sha256 !== record.originalManifestSha256 || source.sourcePath !== sourcePath || source.sourceUrl !== `https://raw.githubusercontent.com/${repo}/${record.vcsRevision}/${sourcePath}`) continue;
      repositoryMapping.sourceManifest = source;
    }
    for (const file of previous.files) {
      const sourceUrl = `https://raw.githubusercontent.com/${repo}/${record.vcsRevision}/${safe(file.sourcePath)}`;
      const filename = path.join(directory, safe(file.path)); await noLink(filename);
      const bytes = await readFile(filename);
      if (file.sourceUrl !== sourceUrl || bytes.length !== file.bytes || hash(bytes) !== file.sha256 || file.sourceSha256 !== file.sha256 || gitBlob(bytes) !== file.sourceGitBlobSha1) throw Error('Reviewed source snapshot text/URL/git blob changed.');
      await put(file.path, bytes); record.files.push(file);
    }
    record.repository = `https://github.com/${repo}`;
    record.repositoryMapping = repositoryMapping;
    record.sourceTree = previous.sourceTree;
    record.sourceReuse = sourceReuse;
    record.status = 'collected-exact-revision-notices';
    return true;
  }
  return false;
}

async function collectReviewedSuccessor(record) {
  const proof=await (record.name==='seahash'?reviewedSeahashNotice:reviewedSimdNotice)(ROOT,record,{noLink}), records={};
  for(const [name,bytes] of Object.entries(proof.files)) records[name]=await put(`provenance/${record.name}-${record.version}/${name}`,bytes);
  const file=records.LICENSE;
  record.files=[{...file,sourcePath:'LICENSE',sourceUrl:proof.sourceUrl??`https://raw.githubusercontent.com/lu-zero/simd_helpers/${proof.noticeRevision}/LICENSE`,sourceSha256:file.sha256,sourceGitBlobSha1:proof.blobSha1}];
  record.reviewedSuccessor={releaseRevision:proof.releaseRevision,noticeRevision:proof.noticeRevision,files:records};
  record.status='collected-reviewed-license-only-successor';
}
async function verifyReviewedSuccessor(record,root) {
  const proof=await (record.name==='seahash'?reviewedSeahashNotice:reviewedSimdNotice)(ROOT,record,{noLink}), successor=record.reviewedSuccessor;
  if(successor?.releaseRevision!==proof.releaseRevision||successor.noticeRevision!==proof.noticeRevision||Object.keys(successor.files??{}).sort().join('|')!==Object.keys(proof.files).sort().join('|')||record.files?.length!==1)throw Error('Reviewed successor metadata mismatch.');
  for(const [name,expected] of Object.entries(proof.files)){const r=successor.files[name];const filename=path.join(root,safe(r?.path));await noLink(filename);const bytes=await readFile(filename);if(r.bytes!==bytes.length||r.sha256!==hash(bytes)||!bytes.equals(expected))throw Error('Reviewed successor evidence mismatch.');}
  const file=record.files[0], license=successor.files.LICENSE;
  if(file.path!==license.path||file.bytes!==license.bytes||file.sha256!==license.sha256||file.sourcePath!=='LICENSE'||file.sourceUrl!==(proof.sourceUrl??`https://raw.githubusercontent.com/lu-zero/simd_helpers/${proof.noticeRevision}/LICENSE`)||file.sourceSha256!==proof.noticeSha256||file.sourceGitBlobSha1!==proof.blobSha1)throw Error('Reviewed successor notice binding mismatch.');
}

async function investigateRemaining(record, pkg, cacheRoot) {
  if (record.name === 'mac' && record.version === '0.1.1') {
    // The archive predates Cargo VCS metadata. Check the official exact tag against
    // every archive file, but do not turn an SPDX-only README into a license text.
    const tagUrl = 'https://api.github.com/repos/reem/rust-mac/git/ref/tags/0.1.1';
    const tag = JSON.parse(await get(tagUrl));
    const revision = '66afc663b68a65633ea165c742b5a9c6734581c2';
    if (tag.object?.type !== 'commit' || tag.object.sha !== revision) throw Error('Official mac release tag changed; re-review required.');
    const treeUrl = `https://api.github.com/repos/reem/rust-mac/git/trees/${revision}?recursive=1`;
    const treeBytes = await get(treeUrl), tree = JSON.parse(treeBytes);
    const dir = path.dirname(pkg.manifest_path);
    const archive = path.join(cacheRoot, path.basename(path.dirname(dir)), `${record.name}-${record.version}.crate`);
    const prefix = `${record.name}-${record.version}/`;
    const members = execFileSync('tar', ['-tf', archive], { encoding: 'utf8', windowsHide: true }).split(/\r?\n/).filter(x => x.startsWith(prefix) && !x.endsWith('/'));
    const matchedArchiveFiles = [];
    for (const member of members) {
      const relative = safe(member.slice(prefix.length)), bytes = fromArchive(archive, member);
      if (tree.tree.find(item => item.path === relative && item.type === 'blob')?.sha !== gitBlob(bytes)) throw Error('Official mac release source differs from archive; no replacement notice accepted.');
      matchedArchiveFiles.push({ path: relative, bytes: bytes.length, sha256: hash(bytes), gitBlobSha1: gitBlob(bytes) });
    }
    record.sourceInvestigation = { tag: '0.1.1', tagUrl, revision, treeUrl, treeResponseSha256: hash(treeBytes), matchedArchiveFiles: matchedArchiveFiles.sort((a, b) => a.path.localeCompare(b.path, 'en')), result: 'All archive files match the official exact-version source tree, which has no conventional license files; README contains only a license declaration.' };
    throw Error('Official mac 0.1.1 tag matches every archive file but contains no full license/notice text.');
  }
  if (record.name === 'seahash' && record.version === '4.1.0') {
    const revision = record.vcsRevision;
    const urls = [`https://gitlab.redox-os.org/redox-os/seahash/-/raw/${revision}/LICENSE`, `https://gitlab.redox-os.org/api/v4/projects/redox-os%2Fseahash/repository/files/LICENSE/raw?ref=${revision}`];
    const attempts = [];
    for (const url of urls) {
      try { const bytes = await get(url); attempts.push({ url, result: 'retrieved-unreviewed', bytes: bytes.length, sha256: hash(bytes) }); }
      catch (error) { attempts.push({ url, result: error.message }); }
    }
    record.sourceInvestigation = { revision, attempts, result: 'Authoritative exact-revision GitLab retrieval attempted; no other-project or template notice substituted.' };
    throw Error('Exact-revision seahash origin/API notice retrieval remains unavailable or requires provider-specific blob verification.');
  }
}

function decodeHtml(text) {
  return text.replace(/&#(x[0-9a-f]+|\d+);|&(amp|lt|gt|quot|apos);/gi, (full, numeric, named) => numeric ? String.fromCodePoint(numeric[0].toLowerCase() === 'x' ? parseInt(numeric.slice(1), 16) : Number(numeric)) : ({ amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" }[named.toLowerCase()]));
}

async function sdkNotice(packages, metadata) {
  const wrapper = packages.find(p => p.name === 'webview2-com-sys' && p.version === '0.38.2');
  if (!wrapper || wrapper.status !== 'collected-exact-revision-notices') throw Error('Exact WebView2 binding package was not verified.');
  const pkg = metadata.packages.find(p => p.name === wrapper.name && p.version === wrapper.version);
  const dir = path.dirname(pkg.manifest_path);
  const cacheRoot = path.join(process.env.CARGO_HOME ?? path.join(os.homedir(), '.cargo'), 'registry/cache');
  const archive = path.join(cacheRoot, path.basename(path.dirname(dir)), `${wrapper.name}-${wrapper.version}.crate`);
  const prefix = `${wrapper.name}-${wrapper.version}`;
  const changelog = fromArchive(archive, `${prefix}/CHANGELOG.md`);
  if (!changelog.toString('utf8').includes('update WebView2 SDK to 1.0.3650.58')) throw Error('Exact SDK version not established by locked archive.');
  const loader = fromArchive(archive, `${prefix}/x64/WebView2LoaderStatic.lib`, 32 * 1024 * 1024);
  const url = 'https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58/License';
  const page = await get(url);
  const match = page.toString('utf8').match(/<pre class="license-file-contents custom-license-container">([\s\S]*?)<\/pre>/);
  if (!match) throw Error('Versioned NuGet license-file section missing.');
  const text = Buffer.from(decodeHtml(match[1]), 'utf8');
  if (!text.toString().startsWith('Copyright (C) Microsoft Corporation.') || !text.toString().includes('Redistribution and use')) throw Error('Unexpected exact-version Microsoft notice; do not substitute.');
  // NuGet adds a random CSP nonce to unrelated markup. Retain the exact source license
  // element, not that unrelated markup, so provenance is deterministic for the text.
  const sourceElement = Buffer.from(match[0], 'utf8');
  const pageRecord = await put('sdk/Microsoft.Web.WebView2-1.0.3650.58/source-license-element.html', sourceElement);
  const file = await put('sdk/Microsoft.Web.WebView2-1.0.3650.58/LICENSE', text);
  return { name: 'Microsoft.Web.WebView2', version: '1.0.3650.58', boundToPackage: { name: wrapper.name, version: wrapper.version, checksum: wrapper.checksum }, bindingEvidence: { archiveChangelogSha256: hash(changelog), staticLoader: { sourcePath: 'x64/WebView2LoaderStatic.lib', sha256: hash(loader), bytes: loader.length } }, sourceDocument: { ...pageRecord, sourceUrl: url, selection: 'Exact UTF-8 pre.license-file-contents outer HTML from the version-specific page; unrelated volatile CSP nonce markup excluded.' }, files: [{ ...file, sourceUrl: url, sourceSha256: pageRecord.sha256, transform: 'UTF-8 HTML pre.license-file-contents content; named/numeric HTML entities decoded; no line-ending/whitespace normalization.' }], status: 'collected-versioned-sdk-notice' };
}

async function verifyCollection() {
  const manifestFile = path.join(output, 'manifest.json'); await noLink(manifestFile);
  const manifestBytes = await readFile(manifestFile);
  const manifest = JSON.parse(manifestBytes);
  const lockBytes = await readFile(path.join(ROOT, 'rust/Cargo.lock'));
  if (manifest.schemaVersion !== 1 || manifest.target !== TARGET || manifest.lockSha256 !== hash(lockBytes)) throw Error('Supplemental manifest does not match current locked Windows graph.');
  const lock = lockPackages(lockBytes.toString('utf8'));
  const metadata = JSON.parse(execFileSync(cargo, ['metadata', '--manifest-path', path.join(ROOT, 'rust/Cargo.toml'), '--format-version', '1', '--filter-platform', TARGET, '--locked', '--offline'], { maxBuffer: 20 * 1024 * 1024, windowsHide: true, encoding: 'utf8' }));
  const selected = new Map(metadata.packages.map(pkg => [`${pkg.name}@${pkg.version}`, pkg]));
  const cacheRoot = path.join(process.env.CARGO_HOME ?? path.join(os.homedir(), '.cargo'), 'registry/cache');
  const coverage = assertSupplementalCoverage(manifest, await coverageContext(manifest, metadata, lock));
  for (const pkg of manifest.packages) {
    const entry = lock.find(x => x.name === pkg.name && x.version === pkg.version && x.source === pkg.source);
    if (!entry?.checksum || entry.checksum !== pkg.checksum || pkg.archiveSha256 !== entry.checksum) throw Error('Supplemental package checksum lacks current lock binding.');
    if (pkg.status === 'collected-exact-revision-notices' && (!/^[a-f0-9]{40}$/.test(pkg.vcsRevision) || !pkg.files.length)) throw Error('Supplemental package is marked collected without exact source/text evidence.');
    const current = selected.get(`${pkg.name}@${pkg.version}`);
    if (!current || current.source !== pkg.source) throw Error('Supplemental package is absent from selected locked Windows metadata.');
    const fresh = await binding(current, lock, cacheRoot);
    if (fresh.registryManifestSha256 !== pkg.registryManifestSha256 || fresh.vcsMetadataSha256 !== pkg.vcsMetadataSha256 || fresh.vcsRevision !== pkg.vcsRevision || fresh.originalManifestSha256 !== pkg.originalManifestSha256) throw Error('Supplemental package metadata differs from current locked archive.');
    if (pkg.sourceReuse) {
      const snapshot = REVIEWED_SNAPSHOTS.find(item => item.id === pkg.sourceReuse.snapshotId && item.sha256 === pkg.sourceReuse.manifestSha256);
      if (!snapshot || snapshot.only && snapshot.only !== `${pkg.name}@${pkg.version}`) throw Error('Supplemental source reuse is not a reviewed immutable snapshot.');
      const filename = path.join(ROOT, snapshot.directory, 'manifest.json'); await noLink(filename);
      const bytes = await readFile(filename);
      if (hash(bytes) !== snapshot.sha256) throw Error('Reviewed source snapshot manifest changed.');
      const prior = JSON.parse(bytes);
      const item = prior.packages.find(item => item.name === pkg.name && item.version === pkg.version && item.source === pkg.source && item.checksum === pkg.checksum);
      if (!item || prior.lockSha256 !== pkg.sourceReuse.snapshotLockSha256 || item.archiveSha256 !== pkg.archiveSha256 || item.registryManifestSha256 !== pkg.registryManifestSha256 || item.vcsMetadataSha256 !== pkg.vcsMetadataSha256 || item.vcsRevision !== pkg.vcsRevision || JSON.stringify(item.files) !== JSON.stringify(pkg.files)) throw Error('Supplemental reused source identity/files differ from reviewed snapshot.');
    }
    if (pkg.status === 'collected-reviewed-license-only-successor') await verifyReviewedSuccessor(pkg,output);
    if (pkg.status === 'collected-exact-revision-notices') {
      const field = current.repository ? 'repository' : 'homepage';
      const declaredUrl = current[field];
      const match = declaredUrl?.match(/^https:\/\/github\.com\/([^/]+)\/([^/#?]+)/i);
      const repository = match ? `https://github.com/${match[1]}/${match[2].replace(/\.git$/, '')}` : null;
      if (!repository || pkg.repository !== repository || pkg.repositoryMapping?.field !== field || pkg.repositoryMapping.declaredUrl !== declaredUrl || pkg.repositoryMapping.archiveManifestSha256 !== fresh.registryManifestSha256) throw Error('Supplemental repository mapping differs from archived Cargo metadata.');
      if (field === 'homepage') {
        const source = pkg.repositoryMapping.sourceManifest;
        const sourcePath = `${pkg.vcsPath ? pkg.vcsPath + '/' : ''}Cargo.toml`;
        const sourceUrl = repository.replace('https://github.com/', 'https://raw.githubusercontent.com/') + '/' + pkg.vcsRevision + '/' + sourcePath;
        if (!source || source.sha256 !== fresh.originalManifestSha256 || source.sourcePath !== sourcePath || source.sourceUrl !== sourceUrl || source.archiveSourcePath !== 'Cargo.toml.orig') throw Error('Supplemental homepage source manifest lacks exact archive/revision binding.');
      }
      for (const file of pkg.files) {
        const expected = repository.replace('https://github.com/', 'https://raw.githubusercontent.com/') + '/' + pkg.vcsRevision + '/' + safe(file.sourcePath);
        if (file.sourceUrl !== expected || file.sourceSha256 !== file.sha256 || !/^[a-f0-9]{40}$/.test(file.sourceGitBlobSha1)) throw Error('Supplemental source URL/digest differs from pinned repository mapping.');
      }
    }
  }
  const freshRecords = [];
  for (const pkg of manifest.packages.filter(pkg => pkg.status === 'collected-exact-revision-notices' && !pkg.sourceReuse)) {
    const tree = pkg.sourceTree;
    if (manifest.collectionPolicy !== 'fresh-pinned-tree' || !tree?.response) throw Error('Fresh source collection lacks retained tree provenance.');
    const treeFile = path.join(output, safe(tree.response.path)); await noLink(treeFile);
    const treeBytes = await readFile(treeFile), body = JSON.parse(treeBytes);
    const repo = pkg.repository.replace('https://github.com/', '');
    if (tree.url !== `https://api.github.com/repos/${repo}/git/trees/${pkg.vcsRevision}?recursive=1` || tree.responseSha256 !== hash(treeBytes) || body.truncated !== false || body.sha !== tree.gitTreeSha1 || !Array.isArray(body.tree)) throw Error('Fresh source tree proof differs from pinned package.');
    const entries = new Map();
    for (const entry of body.tree) { safe(entry.path); if (entries.has(entry.path)) throw Error('Fresh source tree contains duplicate paths.'); entries.set(entry.path, entry); }
    for (const file of [...pkg.files, ...(pkg.repositoryMapping.field === 'homepage' ? [pkg.repositoryMapping.sourceManifest] : [])]) {
      const entry = entries.get(file.sourcePath);
      if (entry?.type !== 'blob' || !['100644', '100755'].includes(entry.mode) || entry.sha !== file.sourceGitBlobSha1) throw Error('Fresh source tree notice/blob proof mismatch.');
    }
    freshRecords.push(tree.response);
    if (tree.retrieval !== undefined || reviewedGitHubTransfer(pkg)) {
      if (!tree.retrieval?.redirect?.body || !tree.retrieval?.repositoryIdentity?.response) throw Error('Reviewed GitHub transfer evidence missing.');
      const redirect = tree.retrieval.redirect.body, repository = tree.retrieval.repositoryIdentity.response;
      const redirectFile = path.join(output, safe(redirect.path)), repositoryFile = path.join(output, safe(repository.path)); await noLink(redirectFile); await noLink(repositoryFile);
      validateGitHubTransferEvidence(pkg, tree.retrieval, { redirectBytes: await readFile(redirectFile), repositoryBytes: await readFile(repositoryFile), tree: body });
      freshRecords.push(redirect, repository);
    }
  }
  for (const record of [...manifest.packages.flatMap(p => p.files), ...freshRecords, ...manifest.sdkComponents.flatMap(p => [p.sourceDocument, ...p.files])]) {
    const file = path.join(output, safe(record.path)); await noLink(file);
    const bytes = await readFile(file);
    if (bytes.length !== record.bytes || hash(bytes) !== record.sha256) throw Error(`Supplemental content hash mismatch: ${record.path}`);
    if (record.sourceGitBlobSha1 && gitBlob(bytes) !== record.sourceGitBlobSha1) throw Error('Supplemental git blob mismatch.');
  }
  for (const sdk of manifest.sdkComponents) {
    const page = await readFile(path.join(output, safe(sdk.sourceDocument.path)));
    const match = page.toString('utf8').match(/<pre class="license-file-contents custom-license-container">([\s\S]*?)<\/pre>/);
    if (!match || sdk.files.length !== 1 || sdk.files[0].sourceSha256 !== hash(page) || hash(Buffer.from(decodeHtml(match[1]), 'utf8')) !== sdk.files[0].sha256) throw Error('Supplemental SDK text does not match retained authoritative HTML source.');
  }
  if (hash(await readFile(path.join(ROOT, 'rust/Cargo.lock'))) !== hash(lockBytes)) throw Error('Cargo.lock changed during supplemental verification.');
  if (hash(await readFile(manifestFile)) !== hash(manifestBytes)) throw Error('Supplemental manifest changed during verification.');
  console.log(json({ verified: true, packages: coverage.packages, collected: coverage.collected, unresolved: coverage.unresolved.length, complete: coverage.complete, sdkComponents: coverage.sdkComponents, manifestSha256: hash(manifestBytes) }));
}

async function bindExistingInventory() {
  // Offline schema binding only: callers copy an existing exact collection to a
  // new output first. Never repair a contradictory summary or recollect notices.
  const filename = path.join(output, 'manifest.json'); await noLink(filename);
  const manifest = JSON.parse(await readFile(filename, 'utf8'));
  const indexFile = path.resolve(argument('--corpus-index') ?? path.join(ROOT, 'artifacts/rust-migration/package/licenses/cargo/manifest.json'));
  await bindInventory(manifest, indexFile);
  if (!Array.isArray(manifest.sdkResults)) {
    manifest.sdkResults = manifest.sdkComponents.map(sdk => ({ name: sdk.name, version: sdk.version, status: sdk.status }));
    for (const gap of manifest.unresolved) if (gap.name === 'Microsoft.Web.WebView2') manifest.sdkResults.push({ ...gap, status: 'unresolved' });
  }
  const lockBytes = await readFile(path.join(ROOT, 'rust/Cargo.lock'));
  if (hash(lockBytes) !== manifest.lockSha256) throw Error('Cannot bind inventory to a stale collection lock.');
  const metadata = JSON.parse(execFileSync(cargo, ['metadata', '--manifest-path', path.join(ROOT, 'rust/Cargo.toml'), '--format-version', '1', '--filter-platform', TARGET, '--locked', '--offline'], { maxBuffer: 20 * 1024 * 1024, windowsHide: true, encoding: 'utf8' }));
  assertSupplementalCoverage(manifest, await coverageContext(manifest, metadata, lockPackages(lockBytes.toString('utf8'))));
  if (hash(await readFile(path.join(ROOT, 'rust/Cargo.lock'))) !== hash(lockBytes)) throw Error('Cargo.lock changed during inventory binding.');
  await writeFile(filename, json(manifest));
  await verifyCollection();
}

async function collect() {
  await noLink(output);
  const lockBytes = await readFile(path.join(ROOT, 'rust/Cargo.lock'));
  const lock = lockPackages(lockBytes.toString('utf8'));
  const metadata = JSON.parse(execFileSync(cargo, ['metadata', '--manifest-path', path.join(ROOT, 'rust/Cargo.toml'), '--format-version', '1', '--filter-platform', TARGET, '--locked', '--offline'], { maxBuffer: 20 * 1024 * 1024, windowsHide: true, encoding: 'utf8' }));
  const indexFile = path.resolve(argument('--corpus-index') ?? path.join(ROOT, 'artifacts/rust-migration/package/licenses/cargo/manifest.json'));
  const indexBytes = discoverRemaining ? null : await readFile(indexFile);
  const index = indexBytes ? JSON.parse(indexBytes) : null;
  if (index && index.lockSha256 !== hash(lockBytes)) throw Error('Source corpus and Cargo.lock differ; regenerate source inventory first.');
  const selected = new Map(metadata.packages.map(p => [`${p.name}@${p.version}`, p]));
  if (discoverRemaining && REMAINING_KEYS.some(key => !selected.has(key))) throw Error('Reviewed remaining package identities changed in the selected Windows graph.');
  const missing = (discoverRemaining ? REMAINING_KEYS.map(key => selected.get(key)) : selectedMissingPackagesFromCorpus(index, { lockSha256: hash(lockBytes), selectedPackages: selectedIdentities(metadata, lock) })).sort((a, b) => a.name.localeCompare(b.name, 'en') || a.version.localeCompare(b.version, 'en'));
  const packages = [], unresolved = [];
  const cacheRoot = path.join(process.env.CARGO_HOME ?? path.join(os.homedir(), '.cargo'), 'registry/cache');
  for (const item of missing) {
    const pkg = selected.get(`${item.name}@${item.version}`);
    const record = await binding(pkg, lock, cacheRoot);
    try {
      if (record.name === 'simd_helpers' && record.version === '0.1.0' || record.name === 'seahash' && record.version === '4.1.0') {
        await collectReviewedSuccessor(record);
      } else if (await reuseReviewedSource(record)) {
        if (record.reusedUnresolvedReason) throw Error(record.reusedUnresolvedReason);
      } else {
        await investigateRemaining(record, pkg, cacheRoot);
        if (record.unresolvedReason) throw Error(record.unresolvedReason);
        await repositoryNotices(record);
      }
    } catch (error) {
      record.files = [];
      record.status = 'unresolved'; record.reason = error.message;
      unresolved.push({ name: record.name, version: record.version, reason: record.reason });
    }
    delete record.unresolvedReason;
    delete record.reusedUnresolvedReason;
    packages.push(record);
  }
  const sdkComponents = [], sdkResults = [];
  if (!discoverRemaining) {
    try { const sdk = await sdkNotice(packages, metadata); sdkComponents.push(sdk); sdkResults.push({ name: sdk.name, version: sdk.version, status: sdk.status }); }
    catch (error) { const gap = { name: 'Microsoft.Web.WebView2', version: '1.0.3650.58', reason: error.message }; unresolved.push(gap); sdkResults.push({ ...gap, status: 'unresolved' }); }
  }
  if (hash(await readFile(path.join(ROOT, 'rust/Cargo.lock'))) !== hash(lockBytes)) throw Error('Cargo.lock changed during collection.');
  if (indexBytes && hash(await readFile(indexFile)) !== hash(indexBytes)) throw Error('Source corpus index changed during collection.');
  const manifest = { schemaVersion: 1, collectionPolicy: 'fresh-pinned-tree', target: TARGET, scope: discoverRemaining ? 'remaining-selected-windows-source-discovery' : 'missing-selected-windows-metadata', lockSha256: hash(lockBytes), corpusIndexSha256: indexBytes ? hash(indexBytes) : null, packages, sdkComponents, sdkResults, unresolved, complete: unresolved.length === 0, limitation: 'Selected exact-revision conventional notices only; no legal conclusion or full binary notice-completeness claim. Installed Evergreen runtime is not redistributed here.' };
  await bindInventory(manifest, indexFile);
  await mkdir(output, { recursive: true }); await writeFile(path.join(output, 'manifest.json'), json(manifest));
  await verifyCollection();
}

if (verify) await verifyCollection(); else if (bindInventoryOnly) await bindExistingInventory(); else await collect();
