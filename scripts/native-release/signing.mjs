// No key discovery or signing command is performed here. A signer, if used, is an
// explicitly supplied host capability. Default verification reads Windows trust.
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {noLinks, fileRecord, sha256} from '../rust-pilot-artifact.mjs';
import {closedObject} from './manifest.mjs';

const exec=promisify(execFile);
const HASH=/^[a-f0-9]{64}$/;
export function projectWindowsAuthenticodeResult(result) {
 closedObject(result,['sha256','signatureStatus','publisher','certificateThumbprint','timestampCertificatePresent']);
 if(typeof result.timestampCertificatePresent!=='boolean') throw Error('Invalid Windows timestamp presence observation.');
 const {timestampCertificatePresent,...signature}=result;
 // Overall WinVerifyTrust validity can rely solely on a currently valid publisher
 // certificate, even when an attached timestamp cannot extend validity. Presence
 // is not independent countersigner trust. Until that capability exists, the
 // actual Windows path must never assert timestampStatus:'valid'.
 return {...signature,timestampStatus:timestampCertificatePresent?'unverified':'absent'};
}
export async function windowsAuthenticodeVerifier(file) {
 if(process.platform!=='win32') throw Error('Actual Windows Authenticode verifier required.');
 const script=`$ErrorActionPreference='Stop'; $env:PSModulePath=Join-Path $PSHOME 'Modules'; $p=$env:MUSEBENCH_SIGNATURE_INPUT; $s=Get-AuthenticodeSignature -LiteralPath $p; $status=if($s.Status -eq 'Valid'){'valid'}elseif($s.Status -eq 'NotSigned'){'unsigned'}else{'invalid'}; $publisher=$null; $thumb=$null; if($s.SignerCertificate){$publisher=$s.SignerCertificate.Subject;$thumb=$s.SignerCertificate.Thumbprint}; [ordered]@{sha256=(Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLowerInvariant();signatureStatus=$status;publisher=$publisher;certificateThumbprint=$thumb;timestampCertificatePresent=[bool]$s.TimeStamperCertificate}|ConvertTo-Json -Compress`;
 const {stdout}=await exec(path.join(process.env.SystemRoot??'C:/Windows','System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoLogo','-NoProfile','-NonInteractive','-Command',script],{windowsHide:true,timeout:30000,maxBuffer:128*1024,env:{...process.env,MUSEBENCH_SIGNATURE_INPUT:file}});
 return projectWindowsAuthenticodeResult(JSON.parse(stdout.trim()));
}
function signingPolicy(policy) {
 if(policy==='unsigned-declared') return {mode:policy};
 closedObject(policy,['mode','publisher','certificateThumbprint']);
 if(policy.mode!=='authenticode-required'||typeof policy.publisher!=='string'||!policy.publisher.trim()||policy.publisher.length>2048||typeof policy.certificateThumbprint!=='string'||!/^[A-F0-9]{40}$/.test(policy.certificateThumbprint)) throw Error('Required signing policy needs a pinned publisher and certificate.');
 return policy;
}
async function checkedPaths(files) {
 if(!Array.isArray(files)||!files.length||files.length>10000) throw Error('Invalid signing file inventory.');
 const seen=new Set();
 for(const file of files) {
  if(typeof file!=='string'||!path.isAbsolute(file)||path.resolve(file)!==file||seen.has(file.toLowerCase())) throw Error('Absolute unique canonical signing paths required.');
  seen.add(file.toLowerCase());await noLinks(file);await fileRecord(file,path.basename(file));
 }
}
export async function verifySigningPolicy({files,policy='unsigned-declared',verifier}={}) {
 const configuration=signingPolicy(policy);await checkedPaths(files);
 const actual=verifier??windowsAuthenticodeVerifier, scope=actual===windowsAuthenticodeVerifier?'windows-authenticode':'injected-verifier';
 if(typeof actual!=='function') throw Error('Invalid signature verifier.');
 const checked=[];
 for(const file of files) {
  const before=await fileRecord(file,path.basename(file)), result=await actual(file), after=await fileRecord(file,path.basename(file));
  closedObject(result,['sha256','signatureStatus','publisher','certificateThumbprint','timestampStatus']);
  if(!HASH.test(result.sha256)||before.sha256!==result.sha256||before.sha256!==after.sha256||before.bytes!==after.bytes) throw Error('Signature hash mismatch or bytes changed during verification.');
  if(!['unsigned','valid','invalid'].includes(result.signatureStatus)||!['absent','valid','unverified'].includes(result.timestampStatus)||!(result.publisher===null||typeof result.publisher==='string'&&result.publisher.length>0&&result.publisher.length<=2048)||!(result.certificateThumbprint===null||typeof result.certificateThumbprint==='string'&&/^[A-F0-9]{40}$/.test(result.certificateThumbprint))) throw Error('Invalid signing result schema.');
  if(configuration.mode==='unsigned-declared') {
   if(result.signatureStatus!=='unsigned'||result.publisher!==null||result.certificateThumbprint!==null||result.timestampStatus!=='absent') throw Error('Unsigned declaration contradicts actual signature status.');
  } else {
   if(result.signatureStatus!=='valid'||result.publisher!==configuration.publisher||result.certificateThumbprint!==configuration.certificateThumbprint) throw Error('Required publisher or certificate signature identity mismatch.');
   if(result.timestampStatus==='unverified') throw Error('Required timestamp trust unavailable: independent countersigner verification is not implemented.');
   if(result.timestampStatus!=='valid') throw Error('Required trusted timestamp missing.');
  }
  checked.push({path:file,...result});
 }
 for(const file of checked) {await noLinks(file.path);if(sha256(await readFile(file.path))!==file.sha256) throw Error('Final signature receipt bytes changed.');}
 return {policy:configuration.mode,files:checked,verified:true,scope,publisherAuthenticated:scope==='windows-authenticode'&&configuration.mode==='authenticode-required'};
}
export async function finalizeNativeArtifacts({files,policy='unsigned-declared',signer,verifier}={}) {
 const configuration=signingPolicy(policy);await checkedPaths(files);
 if(signer!==undefined) {
  if(configuration.mode!=='authenticode-required'||typeof signer!=='function') throw Error('Signer requires explicit Authenticode policy.');
  await signer([...files]);
 }
 const receipt=await verifySigningPolicy({files,policy,verifier});
 // One more read prevents final receipts from relying on pre-stamping hashes.
 for(const file of receipt.files) {await noLinks(file.path);if(sha256(await readFile(file.path))!==file.sha256) throw Error('Final signed bytes changed.');}
 return receipt;
}
