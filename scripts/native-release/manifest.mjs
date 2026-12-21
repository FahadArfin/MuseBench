// Identity validation only. This module has no publication or installed-profile operations.
import {safeRelative, fingerprint, sha256} from '../rust-pilot-artifact.mjs';
import {releaseTargets} from '../release-assets.mjs';

const HASH = /^[a-f0-9]{64}$/;
export const CANDIDATE_KEYS = Object.freeze(['commit','sourceFingerprint','artifactFingerprint','version','platform','arch','channel','appId']);
export function closedObject(value, required, optional = []) {
 if(!value || typeof value !== 'object' || Array.isArray(value) || ![Object.prototype,null].includes(Object.getPrototypeOf(value)) || required.some(key => !Object.hasOwn(value,key)) || Object.keys(value).some(key => !required.includes(key) && !optional.includes(key))) throw Error('Invalid or unknown schema fields.');
}
export function validateCandidate(candidate) {
 closedObject(candidate,CANDIDATE_KEYS);
 if(typeof candidate.commit !== 'string' || !/^[a-f0-9]{40}$/.test(candidate.commit) || typeof candidate.sourceFingerprint !== 'string' || !HASH.test(candidate.sourceFingerprint) || typeof candidate.artifactFingerprint !== 'string' || !HASH.test(candidate.artifactFingerprint) || typeof candidate.version !== 'string' || candidate.version.length > 40 || !/^\d+\.\d+\.\d+$/.test(candidate.version)) throw Error('Invalid candidate commit, fingerprint or version.');
 if(candidate.platform !== 'win32' || candidate.arch !== 'x64' || !releaseTargets().includes(`${candidate.platform}-${candidate.arch}`)) throw Error('Unsupported native platform or architecture.');
 if(!['experimental','stable'].includes(candidate.channel)) throw Error('Invalid candidate channel.');
 const expected = candidate.channel === 'stable' ? 'local.musebench.desktop' : 'local.musebench.native.experimental';
 if(candidate.appId !== expected) throw Error('Native appId identity mismatch; pilot identity is fixture-only.');
 return Object.freeze({...candidate});
}
function inventory(records, actual, label) {
 if(!Array.isArray(records) || records.length < 1 || records.length > 50000 || !(actual instanceof Map) || actual.size !== records.length) throw Error(`Invalid ${label} inventory.`);
 let previous = ''; const seen = new Set();
 for(const file of records) {
  closedObject(file,['path','bytes','sha256']);safeRelative(file.path);
  const key = file.path.toLowerCase();
  if(seen.has(key) || file.path <= previous || !Number.isSafeInteger(file.bytes) || file.bytes < 0 || file.bytes > 0xffffffff || !HASH.test(file.sha256)) throw Error(`Invalid ${label} inventory path, ordering, size or hash.`);
  seen.add(key); previous = file.path;
  const bytes = actual.get(file.path);
  if(!(bytes instanceof Uint8Array) || bytes.byteLength !== file.bytes || sha256(bytes) !== file.sha256) throw Error(`${label} inventory size/hash mismatch: ${file.path}`);
 }
 return fingerprint(records);
}
function retainedDependencies(dependencies) {
 const files = new Map(dependencies.files.map(file => [file.path,file]));
 if(!Array.isArray(dependencies.retained) || dependencies.retained.length !== 3) throw Error('Missing retained dependency declarations.');
 const kinds = new Set();
 for(const dependency of dependencies.retained) {
  closedObject(dependency,['kind','version','files','licensePaths','processCost','resourceCost']);
  if(!['node','webview','export'].includes(dependency.kind) || kinds.has(dependency.kind) || typeof dependency.version !== 'string' || !dependency.version || dependency.version.length > 120) throw Error('Invalid retained dependency identity.');
  kinds.add(dependency.kind);
  for(const key of ['files','licensePaths']) {
   const values = dependency[key];
   if(!Array.isArray(values) || !values.length || values.length > 50000 || new Set(values).size !== values.length) throw Error('Missing dependency files or license inventory.');
   for(const name of values) {safeRelative(name); if(!files.has(name) || files.get(name).bytes < 1) throw Error('Missing retained dependency file or license bytes.');}
  }
  if(dependency.processCost !== 'included-in-full-feature-measurement' || dependency.resourceCost !== 'included-in-full-feature-measurement') throw Error('Retained dependency process/resource cost declaration required.');
 }
}

/** `files` contains freshly read final byte maps, never caller-declared hash records.
 * Identity is integrity/source binding only; signing and release acceptance require independent receipts.
 */
export function validateNativeManifest(manifest, files) {
 closedObject(manifest,['schemaVersion','purpose','candidate','files','source','dependencies','signingPolicy']);
 if(JSON.stringify(manifest).length > 16 * 1024 * 1024 || manifest.schemaVersion !== 1 || manifest.purpose !== 'MuseBench native delivery') throw Error('Invalid native manifest.');
 const candidate = validateCandidate(manifest.candidate);
 if(!['unsigned-declared','authenticode-required'].includes(manifest.signingPolicy)) throw Error('Invalid signing policy.');
 closedObject(files,['artifact','source','dependencies']);
 closedObject(manifest.source,['files','fingerprint']);
 closedObject(manifest.dependencies,['files','fingerprint','retained']);
 const artifactFingerprint = inventory(manifest.files,files.artifact,'artifact');
 const sourceFingerprint = inventory(manifest.source.files,files.source,'source');
 const dependencyFingerprint = inventory(manifest.dependencies.files,files.dependencies,'dependency');
 if(artifactFingerprint !== candidate.artifactFingerprint || sourceFingerprint !== candidate.sourceFingerprint || sourceFingerprint !== manifest.source.fingerprint || dependencyFingerprint !== manifest.dependencies.fingerprint) throw Error('Native inventory fingerprint mismatch.');
 const artifacts = new Map(manifest.files.map(file => [file.path,file]));
 for(const dependency of manifest.dependencies.files) {
  const artifact = artifacts.get(dependency.path);
  if(!artifact || artifact.bytes !== dependency.bytes || artifact.sha256 !== dependency.sha256) throw Error('Retained dependency must be bound into final artifact inventory.');
 }
 retainedDependencies(manifest.dependencies);
 return Object.freeze({...candidate,dependencyFingerprint,signingPolicy:manifest.signingPolicy,publisherAuthenticated:false,publicationAvailable:false});
}
