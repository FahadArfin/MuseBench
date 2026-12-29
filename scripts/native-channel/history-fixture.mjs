// Synthetic H3 test input only. The paired source copies these two files into
// its own disposable profile and rewrites the manifest root for each run.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { lstat, mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';

const seed = 20261105;
const paths = { messages: 'corpus/messages.json', streams: 'corpus/streams.json' };
// Frozen by de210cc7:src/compat/rust-code-fixture-plan.mjs.
const corpusHashes = {
    messages: '29cd0b7a10338b3fc636540b9eebc39bcfa015c2dd25bb1ffa6789ed97a64bd6',
    streams: '77689f04f929c002d889638fe190334ddf91a5681066e10c1355505021a76c6b',
};
const digest = bytes => createHash('sha256').update(bytes).digest('hex');

// History subset of de210cc7:scripts/rust-migration-fixtures.mjs.
let rng = seed;
function random() {
    rng = (Math.imul(rng, 1664525) + 1013904223) >>> 0;
    return rng / 2 ** 32;
}
const variants = [
    'A short reproducible paragraph.',
    '```typescript\nconst route = "🧭";\nconsole.log(route);\n```',
    '| Heading | Value |\n| --- | --- |\n| Table | deterministic |',
    '[Fixture link](https://example.invalid/offline) — 你好，世界 · مرحبا بالعالم · 🧭',
];
const messages = Array.from({ length: 10000 }, (_, i) => ({
    id: `message-${String(i).padStart(5, '0')}`,
    role: i % 2 ? 'assistant' : 'user',
    at: new Date(Date.UTC(2026, 10, 5) + i * 1000).toISOString(),
    text: `Message ${i}\n\n${variants[i % 4]}\n\n` +
        'Variable height paragraph with Unicode é. '.repeat(1 + Math.floor(random() * 28)),
}));
const streams = Array.from({ length: 4 }, (_, i) => ({
    id: `chat-${i}`,
    events: Array.from({ length: 1200 }, (_, n) => ({
        atMs: n * 100 + i * 17,
        text: n % 25 === 0 ? `\n\n${variants[(n / 25 + i) % 4]}\n` : `${i}:${n} 🧭 `,
    })),
}));

let dir = process.cwd();
for (const part of ['artifacts', 'rust-migration-continuation', 'draft-diagnosis', 'f-bd277d2e', 'corpus']) {
    dir = path.join(dir, part);
    await mkdir(dir, { recursive: true });
    assert.ok((await lstat(dir)).isDirectory(), 'Expected a fixture directory without links');
}
const root = path.dirname(dir);

async function createOrRead(name, value) {
    const file = path.join(root, name);
    try {
        await writeFile(file, JSON.stringify(value) + '\n', { flag: 'wx' });
    } catch (error) {
        if (error.code !== 'EEXIST') throw error;
    }
    assert.ok((await lstat(file)).isFile(), 'Expected a regular fixture file');
    return readFile(file);
}

for (const [key, data] of Object.entries({ messages, streams })) {
    const bytes = await createOrRead(paths[key], data);
    assert.equal(digest(bytes), corpusHashes[key], `Unexpected H3 ${key} hash`);
}
const manifest = JSON.parse(await createOrRead('manifest.json', {
    schemaVersion: 1, seed, root, paths, corpusHashes,
}));
assert.equal(manifest.schemaVersion, 1);
assert.equal(manifest.seed, seed);
for (const key of Object.keys(paths)) {
    assert.equal(manifest.paths[key], paths[key]);
    assert.equal(manifest.corpusHashes[key], corpusHashes[key]);
}
console.log('Verified synthetic H3 history and streams', corpusHashes);
