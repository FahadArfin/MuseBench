import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {stat} from 'node:fs/promises';
import path from 'node:path';
const wave=process.argv[2], dir=path.dirname(wave);
assert(path.isAbsolute(wave));
const framework=path.join(process.env.SystemRoot,'Microsoft.NET/Framework64/v4.0.30319/csc.exe');
const assembly=path.join(process.env.SystemRoot,'Microsoft.NET/assembly/GAC_MSIL/System.Speech/v4.0_4.0.0.0__31bf3856ad364e35/System.Speech.dll');
const opts={windowsHide:true,timeout:30000,encoding:'utf8'};
function compile(name,source){
  const exe=path.join(dir,name+'.exe');
  execFileSync(framework,['/nologo','/target:exe','/platform:anycpu','/out:'+exe,'/reference:'+assembly,'/reference:System.Web.Extensions.dll',path.resolve(source)],opts);
  return exe;
}
execFileSync(compile('synthesize','test/fixtures/native-speech-synthetic.cs'),[wave],opts);
assert.ok((await stat(wave)).size>44);
const lines=execFileSync(compile('original-speech','native/windows-speech.cs'),['--wave',wave],opts).trim().split(/\r?\n/).map(line=>JSON.parse(line));
assert.ok(lines.some(line=>line.kind==='done'));
const language=lines.find(line=>line.kind==='listening')?.language;
const words=lines.filter(line=>line.kind==='text').map(line=>line.text).join(' ');
assert.equal(language,'en-US');
assert.equal(words.toLowerCase(),'the red folder is on the table');
process.stdout.write(JSON.stringify({words,language}));
