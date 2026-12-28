import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, symlink, writeFile, truncate } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { captureRustSourceInputs, assertStableRustSourceInputs } from '../native-release/continuation.mjs';
import { COMPILED_SOURCE_FILE_LIMIT } from '../rust-pilot-artifact.mjs';

test('concurrent inventory is deterministic and rejects drift, links and oversized sources', async t => {
    const sourceRoot = await mkdtemp(join(tmpdir(), 'mb-inputs-'));
    t.after(() => rm(sourceRoot, {recursive:true, force:true}));
    const src = join(sourceRoot, 'rust');
    await mkdir(src);
    const read = () => captureRustSourceInputs({sourceRoot});
    const names = Array.from({length:24}, (_,i) => i + '.rs');
    await Promise.all(names.map(name => writeFile(join(src,name),'// ' + name)));
    const first = await read();
    assert.deepEqual(first.files.map(f=>f.path),names.sort());
    assertStableRustSourceInputs(first,await read());
    await writeFile(join(src,'1.rs'),'// changed');
    const second = await read();
    assert.throws(() => assertStableRustSourceInputs(first,second));
    await truncate(join(src,'2.rs'),COMPILED_SOURCE_FILE_LIMIT + 1);
    await assert.rejects(read, /budget exceeded/);
    await truncate(join(src,'2.rs'),0);
    await mkdir(join(sourceRoot,'outside'));
    await symlink(join(sourceRoot,'outside'), join(src,'linked'),'junction');
    await assert.rejects(read, /links and junctions/);
});
