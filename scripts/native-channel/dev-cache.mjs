// Restore checkout times only for byte-identical Rust dependencies on a cache hit.
// Cargo will otherwise rebuild vendored procedural macros and their entire graph.
// Never restore timestamps for the application, build identity or untracked files.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync, lstatSync, utimesSync } from 'node:fs';

if (process.env.GITHUB_ACTIONS !== 'true' || process.env.CARGO_PROFILE_RELEASE_OPT_LEVEL !== '0')
    throw new Error('Development runner only');
const index = 'artifacts/dev-cache/index.json';
const previous = existsSync(index) ? JSON.parse(readFileSync(index, 'utf8')) : {};
const next = {};
const paths = execFileSync('git', ['ls-files', '-z', '--', 'rust/vendor', 'rust/crates', ':!rust/crates/musebench-desktop'], {encoding:'utf8'}).split('\0').filter(Boolean);
let reused = 0;
for (const path of paths) {
    const stat = lstatSync(path);
    if (!stat.isFile()) throw new Error('Unexpected dependency link');
    const hash = createHash('sha256').update(readFileSync(path)).digest('hex');
    const old = previous[path];
    let time = Math.floor(stat.mtimeMs);
    if (old?.hash === hash && Number.isSafeInteger(old.time) && old.time > 0 && old.time < time) {
        time = old.time;
        utimesSync(path, stat.atime, new Date(time));
        reused++;
    }
    next[path] = {hash, time};
}
writeFileSync(index, JSON.stringify(next));
console.log('Restored checkout times for %d of %d dependency files',reused,paths.length);
