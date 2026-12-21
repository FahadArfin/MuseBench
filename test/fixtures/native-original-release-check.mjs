import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHash } from 'node:crypto';
import { EventEmitter } from 'node:events';
import { createAppUpdates } from '../../electron/app-updates.mjs';
import { stageRelease, collectRelease } from '../../scripts/release-assets.mjs';

const root = await mkdtemp(join(tmpdir(), 'musebench-native-release-check-'));
try {
  const releaseDir = join(root, 'build'), inputDir = join(root, 'stage'), outputDir = join(root, 'release');
  await mkdir(releaseDir);
  const version = '1.2.3', commit = 'a'.repeat(40), name = 'MuseBench-Setup-1.2.3.exe';
  const bytes = Buffer.from('Inert fixture. Never executed.');
  const sha512 = createHash('sha512').update(bytes).digest('base64');
  await writeFile(join(releaseDir, name), bytes);
  await writeFile(join(releaseDir, 'latest.yml'), JSON.stringify({version, files: [{url:name,size:bytes.length,sha512}],path:name,sha512}));
  await stageRelease({ releaseDir, outDir:join(inputDir,'windows'), platform:'win32', arch:'x64', version, commit });
  await collectRelease({ inputDir, outputDir, version, commit });
  const names = [name, 'latest.yml', 'release-manifest.json'];
  const assets = await Promise.all(names.map(async(name, i) => {
    const data = await readFile(join(outputDir, name)), id = 10 + i;
    return { id, name, size:data.length, digest:'sha256:'+createHash('sha256').update(data).digest('hex'), state:'uploaded',
      url:'https://api.github.com/repos/FahadArfin/MuseBench/releases/assets/'+id,
      browser_download_url:'https://github.com/FahadArfin/MuseBench/releases/download/v1.2.3/'+name };
  }));
  const listing = {id:1,tag_name:'v1.2.3',draft:false,prerelease:false,url:'https://api.github.com/repos/FahadArfin/MuseBench/releases/1',
    html_url:'https://github.com/FahadArfin/MuseBench/releases/tag/v1.2.3',assets};
  listing.body = '<h2>New</h2><DIV>Faster &amp; clearer 😃.</DIV><sCRipt>hidden()</sCRipt><style>private style</style><p>Use &lt;local&gt;</p>\u202e';
  listing.published_at = '2026-10-29T14:00:00+02:00';
  const updater = new EventEmitter();
  updater.checkForUpdates = async () => updater.emit('update-available',{version,releaseNotes:listing.body,releaseDate:listing.published_at});
  const service = createAppUpdates({updater,version:'1.0.0',enabled:true,isBusy:()=>false});
  const {releaseNotes, releaseDate} = await service.dispatch('check');
  service.close();
  process.stdout.write(JSON.stringify({listing,releaseNotes,releaseDate, manifest:await readFile(join(outputDir,'release-manifest.json'),'utf8')}));
} finally { await rm(root,{recursive:true,force:true}); }
