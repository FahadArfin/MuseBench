import {X509Certificate,createPrivateKey,createHash} from 'node:crypto';
import {createSecureContext} from 'node:tls';
import assert from 'node:assert/strict';
let raw='';for await(const chunk of process.stdin)raw+=chunk;
const {cert,key}=JSON.parse(raw);const x=new X509Certificate(cert);const privateKey=createPrivateKey(key);
assert.equal(x.checkPrivateKey(privateKey),true);assert.equal(x.ca,true);assert.match(x.subject,/CN=MuseBench desktop/);assert.match(x.subjectAltName,/DNS:localhost/);assert.match(x.subjectAltName,/IP Address:127\.0\.0\.1/);assert.equal(privateKey.asymmetricKeyType,'rsa');assert.equal(privateKey.asymmetricKeyDetails.modulusLength,2048);
createSecureContext({cert,key,minVersion:'TLSv1.2'});
console.log(JSON.stringify({fingerprint:createHash('sha256').update(x.raw).digest('hex'),validTo:Date.parse(x.validTo)}));
