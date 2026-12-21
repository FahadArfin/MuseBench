import assert from 'node:assert/strict';
import {access, mkdtemp, readFile, rmdir, unlink, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {createDesktopAssist} from '../../electron/desktop-assist.mjs';

const [operation, directory] = process.argv.slice(2);
assert.ok(path.isAbsolute(directory));
// Open the original writer on its own cold profile. The active native fixture owns the destination.
const writerDirectory = operation === 'seed' ? await mkdtemp(path.join(tmpdir(), 'musebench-desktop-policy-')) : directory;
const file = path.join(writerDirectory, 'desktop-assist.json');
if (operation === 'seed') {
    // Both paths are inert labels in the disposable profile. No executable is created or opened.
    const apps = ['a', 'b'].map((key, index) => ({
        id: key.repeat(64), name: 'Editor Ω', path: path.join(directory, 'Tool ' + index, 'Editor.exe'),
    }));
    for (const app of apps) await assert.rejects(access(app.path));
    await writeFile(file, JSON.stringify({version: 1, enabled: true, apps}), {flag: 'wx'});
} else {
    assert.equal(operation, 'read');
}
const original = await createDesktopAssist({
    dataDir: writerDirectory, platform: 'win32', getState() { throw new Error('No live session in this fixture'); },
    helper: operation === 'seed' ? {available: true, call() { throw new Error('Unexpected desktop request'); }} : undefined,
});
try {
    if (operation === 'seed') await original.command({type: 'set', enabled: true});
    const state = await original.command({type: 'status'});
    const bytes = JSON.parse(await readFile(file, 'utf8'));
    assert.deepEqual(state.allowedApps, bytes.apps);
    assert.equal(state.enabled, bytes.enabled);
    assert.equal(state.pending, null);
    assert.equal(state.active, null);
    if (operation === 'seed') await writeFile(path.join(directory, 'desktop-assist.json'), await readFile(file), {flag: 'wx'});
    console.log(JSON.stringify(state));
} finally {
    await original.close();
    if (operation === 'seed') { await unlink(file); await rmdir(writerDirectory); }
}
