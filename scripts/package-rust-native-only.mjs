import assert from 'node:assert/strict';
import { lstat, mkdir, readFile, rename, writeFile, copyFile } from 'node:fs/promises';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { captureRustSourceInputs, collectRustCompiledResources, assertCleanContinuationSource } from './native-release/continuation.mjs';
import { cargoLicenses, selectWindowsPackages } from './package-rust-pilot.mjs';
import { integrateSupplementalLicenses } from './rust-pilot-supplemental.mjs';
import { inspectStandaloneBuild } from './native-release/standalone-graph.mjs';
import { artboardFontNotice, INTER_NOTICE_PATH } from './rust-pilot-artifact.mjs';
import { checkDirectories, fileRecord, fingerprint, inventory, noLinks, safeRelative, sha256, validateCompiledResources, validatePilotPackage, verifyGpuiShaderExecutable, within } from './rust-pilot-artifact.mjs';
const ROOT = fileURLToPath(new URL('../', import.meta.url));
const PIN = 'rust/crates/musebench-platform/src/artifact/native_only_notices.json';
const TARGET = 'x86_64-pc-windows-msvc';
const PURPOSE = 'MuseBench native-only local Windows portable';
const run = promisify(execFile);
const json = value => Buffer.from(JSON.stringify(value, null, 2) + '\n');
const key = p => [p.name, p.version, p.source].join('\0');
const sortBy = field => (a, b) => a[field] < b[field] ? -1 : a[field] > b[field] ? 1 : 0;
const record = (name, buffer) => ({ path: name, bytes: buffer.length, sha256: sha256(buffer) });
// Select the authentic text bytes from the reviewed Windows Cargo closure.
// Content-addressed aliases let multiple packages share a notice while every
// attribution retains its package, version, license, upstream filename and hash.
export function nativeNoticeIndex(manifest) {
    assert.equal(manifest.licenses.resolutionAuthority, 'validated-build-receipt');
    return projectNotices(manifest);
}
function projectNotices(manifest) {
    const license = manifest.licenses, proof = license.supplemental, selection = proof.windowsSelection;
    assert.equal(selection.authority, 'fresh-locked-offline-cargo');
    assert.equal(selection.target, TARGET);
    assert.equal(selection.lockSha256, license.lockSha256);
    assert.equal(proof.coverage.complete, true);
    assert.deepEqual(proof.unresolved, []);
    const files = new Map(manifest.files.map(file => [file.path, file]));
    const definitions = new Map(license.packages.map(p => [key(p), p]));
    const sources = new Map();
    function notice(relative, name) {
        safeRelative(relative);
        assert.match(relative, /^licenses\/(cargo|supplemental\/cargo|supplemental\/sdk|supplemental\/provenance\/(?:seahash-4\.1\.0|simd_helpers-0\.1\.0))\//);
        const file = files.get(relative);
        assert.ok(file && file.bytes > 0 && file.bytes < 4 * 1024 * 1024);
        assert.match(file.sha256, /^[0-9a-f]{64}$/);
        sources.set(file.sha256, relative);
        return { name, bytes: file.bytes, sha256: file.sha256 };
    }
    const packages = [...selection.packages].sort((a, b) => key(a) < key(b) ? -1 : 1).map(selected => {
        const p = definitions.get(key(selected));
        assert.ok(p?.files?.length);
        const texts = p.files.map(item => {
            const ref = notice(item.path, item.sourcePath);
            assert.equal(item.sha256, ref.sha256);
            assert.equal(item.bytes, ref.bytes);
            return ref;
        }).sort(sortBy('name'));
        return { ...selected, checksum: p.checksum, license: p.declaredLicense, notices: texts };
    });
    const sdk = proof.sdkComponents.map(p => ({ name: p.name, version: p.version, boundToPackage: p.boundToPackage,
        notices: p.files.map(f => notice('licenses/supplemental/' + f, path.posix.basename(f))) })).sort(sortBy('name'));
    return { index: { schemaVersion: 1, target: TARGET, cargoLockSha256: license.lockSha256, packages, sdk }, sources };
}
// Collect directly from the standalone build, using the same archive,
// locked Windows closure, SDK and supplemental proof checks as the pilot.
// A preview may propose hashes, but can never be used as a package receipt.
async function standaloneNotices(sourceRoot, directory, cargoMetadataFile, resolutionProof) {
    assert.ok(path.isAbsolute(directory) && within(sourceRoot, directory));
    const cargo = await cargoLicenses({ sourceRoot, cargoMetadataFile, resolutionProof });
    const licenses = cargo.manifest;
    const extra = await integrateSupplementalLicenses({
        sourceRoot, directory, licenses, bindings: cargo.bindings,
        selectWindowsPackages: () => selectWindowsPackages(sourceRoot),
    });
    assert.ok(extra && licenses.supplemental?.scope === 'missing-selected-windows-metadata');
    const mapping = new Map(cargo.mapping);
    for (const [name, file] of extra.mapping) {
        assert.ok(!mapping.has(name), 'Duplicate supplemental notice');
        mapping.set(name, file);
    }
    const records = [...cargo.records, ...extra.records];
    assert.equal(new Set(records.map(f => f.path)).size, records.length);
    assert.equal(mapping.size, records.length);
    const manifest = { licenses, files: records };
    if (!cargoMetadataFile) {
        assert.equal(licenses.resolutionAuthority, 'fresh-locked-offline-cargo');
        const { index } = projectNotices(manifest);
        await cargo.assertStable();
        return { index };
    }
    const { index, sources } = nativeNoticeIndex(manifest);
    return { index, sources, mapping, stable: cargo.assertStable };
}

// Registry archives sometimes omit upstream license files. The reviewed
// fallback is limited to exact package identities and the pinned WebView2 SDK.
// The final index, including every notice hash, must match the compiled pin.
export async function reviewedNotices(sourceRoot, cargo) {
    const directory = path.join(sourceRoot, 'licenses/standalone');
    const file = path.join(directory, 'supplement.json');
    await noLinks(file);
    const supplement = JSON.parse(await readFile(file, 'utf8'));
    const selection = await selectWindowsPackages(sourceRoot);
    assert.equal(selection.lockSha256, cargo.manifest.lockSha256);
    const available = new Map(cargo.manifest.packages.map(p => [key(p), p]));
    const missing = new Map(supplement.packages.map(p => [key(p), p]));
    const sources = new Map(), mapping = new Map();
    function add(notice, source) {
        assert.match(notice.sha256, /^[0-9a-f]{64}$/);
        assert.ok(notice.bytes > 0 && notice.bytes < 4 * 1024 * 1024);
        sources.set(notice.sha256, notice.sha256);
        mapping.set(notice.sha256, source ?? path.join(directory, notice.sha256 + '.txt'));
        return notice;
    }
    const packages = [...selection.packages].sort((a, b) => key(a) < key(b) ? -1 : 1).map(selected => {
        const p = available.get(key(selected));
        assert.ok(p);
        const entry = { ...selected, checksum: p.checksum, license: p.declaredLicense };
        if (!p.files.length) {
            const prior = missing.get(key(selected));
            assert.ok(prior?.notices?.length && p.checksum && prior.checksum === p.checksum
                && prior.license === entry.license, 'No reviewed notice for ' + selected.name);
            missing.delete(key(selected));
            return { ...entry, notices: prior.notices.map(n => add(n)) };
        }
        const notices = p.files.map(f => add({ name: f.sourcePath, bytes: f.bytes, sha256: f.sha256 },
            cargo.mapping.get(f.path)));
        return { ...entry, notices };
    });
    assert.equal(missing.size, 0);
    assert.equal(supplement.sdk.length, 1);
    for (const sdk of supplement.sdk) {
        assert.ok(packages.some(p => p.name === sdk.boundToPackage.name &&
            p.version === sdk.boundToPackage.version && p.checksum === sdk.boundToPackage.checksum));
        assert.ok(sdk.notices.length);
        for (const n of sdk.notices) add(n);
    }
    for (const [hash, src] of mapping) {
        await noLinks(src);
        assert.equal(sha256(await readFile(src)), hash);
    }
    return { index: { schemaVersion: 1, target: TARGET, cargoLockSha256: selection.lockSha256,
        packages, sdk: supplement.sdk }, sources, mapping, stable: cargo.assertStable };
}


export async function previewNativeNoticePins({ sourceRoot = ROOT, supplementalLicenses }) {
    const { index } = await standaloneNotices(path.resolve(sourceRoot), supplementalLicenses);
    return { cargoLockSha256: index.cargoLockSha256, indexSha256: sha256(json(index)),
        packages: index.packages.length, sdk: index.sdk.length };
}

export async function packageNativeOnly({ sourceRoot = ROOT, destination, buildReceipt, noticePackage, noticeManifestSha256, supplementalLicenses }) {
    sourceRoot = path.resolve(sourceRoot);
    const gitHead = await assertCleanContinuationSource(sourceRoot);
    assert.ok(path.isAbsolute(destination) && path.isAbsolute(buildReceipt) && within(path.join(sourceRoot, 'artifacts/rust-migration-continuation'), buildReceipt));
    if (supplementalLicenses !== undefined) {
        assert.ok(path.isAbsolute(supplementalLicenses) && noticePackage === undefined && noticeManifestSha256 === undefined,
            'Supply a bound supplemental collection or a validated notice package, never both');
    } else if (noticePackage !== undefined || noticeManifestSha256 !== undefined) {
        assert.match(noticeManifestSha256, /^[0-9a-f]{64}$/);
    }
    destination = path.resolve(destination);
    await noLinks(destination);
    await mkdir(path.dirname(destination), { recursive: true });
    await assert.rejects(lstat(destination), { code: 'ENOENT' });
    const stage = destination + '.staging-' + randomUUID();
    await noLinks(buildReceipt);
    const raw = await readFile(buildReceipt);
    assert.ok(raw.length <= 48 * 1024 * 1024);
    const build = JSON.parse(raw);
    assert.equal(build.schemaVersion, 1);
    assert.equal(build.executableFlavor, 'standalone-workspace');
    assert.deepEqual(build.standaloneGraph, await inspectStandaloneBuild(sourceRoot, build.compiledResources.generated));
    assert.equal(build.sourceInputsStable, true);
    assert.equal(build.sourceCommit, gitHead);
    const inputs = await captureRustSourceInputs({ sourceRoot });
    assert.deepEqual(inputs.files, build.files);
    assert.equal(fingerprint(inputs.files), build.sourceFingerprint);
    assert.equal(build.build.exitCode, 0);
    assert.equal(build.build.metadataExitCode, 0);
    assert.equal(build.build.effectiveCompiler.wrappersDisabled, true);
    const metadataFile = path.join(path.dirname(buildReceipt), 'cargo-metadata.json');
    await noLinks(metadataFile);
    assert.equal(sha256(await readFile(metadataFile)), build.cargoResolution.metadataSha256);
    assert.match(build.build.effectiveCompiler.sha256, /^[0-9a-f]{64}$/);
    const compiled = await collectRustCompiledResources({ sourceRoot, generated: build.compiledResources.generated });
    assert.deepEqual(compiled, build.compiledResources);
    validateCompiledResources(compiled, [...inputs.files.map(f => ({ ...f, path: 'rust/' + f.path })), ...compiled.files, ...compiled.generated.records]);
    assert.equal(build.executable.path, 'rust/target/release/MuseBenchPilot.exe');
    const exe = path.join(sourceRoot, build.executable.path);
    await noLinks(exe);
    verifyGpuiShaderExecutable(compiled.generated, await readFile(exe));
    assert.deepEqual(await fileRecord(exe, build.executable.path), build.executable);
    let donor, notices;
    if (supplementalLicenses) {
        notices = await standaloneNotices(sourceRoot, supplementalLicenses, metadataFile, build.cargoResolution);
        assert.ok(notices.mapping && notices.stable);
    } else if (noticePackage === undefined) {
        notices = await reviewedNotices(sourceRoot, await cargoLicenses({ sourceRoot, cargoMetadataFile: metadataFile, resolutionProof: build.cargoResolution }));
    } else {
        donor = await validatePilotPackage({ directory: noticePackage, expectedManifestSha256: noticeManifestSha256 });
        assert.equal(donor.source.rustBuildMatches, true);
        assert.equal(donor.source.gitDirty, false);
        assert.equal(donor.status, 'candidate');
        notices = nativeNoticeIndex(donor);
    }
    const { index, sources } = notices;
    const indexBytes = json(index);
    const selection = await selectWindowsPackages(sourceRoot);
    assert.deepEqual(selection.packages.map(key).sort(), index.packages.map(key).sort());
    assert.equal(selection.lockSha256, index.cargoLockSha256);
    const pin = JSON.parse(await readFile(path.join(sourceRoot, PIN)));
    assert.equal(pin.cargoLockSha256, index.cargoLockSha256);
    assert.equal(pin.indexSha256, sha256(indexBytes));
    assert.equal(build.cargoResolution.lockSha256, pin.cargoLockSha256);
    const payload = [];
    await mkdir(stage);
    async function save(name, buffer) { const target = path.join(stage, name); await mkdir(path.dirname(target), { recursive: true }); await writeFile(target, buffer, { flag: 'wx' }); payload.push(record(name, buffer)); }
    await copyFile(exe, path.join(stage, 'MuseBenchPilot.exe'));
    payload.push({ ...build.executable, path: 'MuseBenchPilot.exe' });
    const shader = compiled.generated;
    const ranges = shader.linkage.ranges.map(({ name, bytes, sha256 }) => ({ name, bytes, sha256 }));
    assert.equal(sha256(Buffer.from(JSON.stringify(ranges))), pin.shaderRangesSha256);
    const originalReceiptSha256 = sha256(raw);
    const proof = json({ schemaVersion: 1, kind: 'windows-native-compiled-inputs', executableFlavor:build.executableFlavor, originalReceiptSha256, sourceCommit: gitHead, sourceInputsStable: true,
        sourceFingerprint: build.sourceFingerprint, executable: build.executable, files: build.files, cargoResolution: build.cargoResolution,
        build: { exitCode: build.build.exitCode, metadataExitCode: build.build.metadataExitCode, effectiveCompiler: { sha256: build.build.effectiveCompiler.sha256, wrappersDisabled: build.build.effectiveCompiler.wrappersDisabled } },
        compiledResources: { schemaVersion: compiled.schemaVersion, scope: compiled.scope, files: compiled.files,
            generated: { schemaVersion: shader.schemaVersion, scope: shader.scope, executable: shader.executable, linkage: shader.linkage } } });
    await save('provenance/native-build.json', proof);
    await save('notices/index.json', indexBytes);
    const fontNotice = artboardFontNotice(compiled.files);
    if (fontNotice) {
        const expected = { ...fontNotice, path: INTER_NOTICE_PATH };
        if (donor) assert.deepEqual(donor.files.find(file => file.path === INTER_NOTICE_PATH), expected);
        else safeRelative(fontNotice.path);
        const fontPath = donor ? path.join(noticePackage, INTER_NOTICE_PATH) : path.join(sourceRoot, fontNotice.path);
        await noLinks(fontPath);
        const text = await readFile(fontPath);
        assert.equal(text.length, expected.bytes);
        assert.equal(sha256(text), expected.sha256);
        await save(INTER_NOTICE_PATH, text);
    }
    for (const [hash, relative] of sources) {
        const src = donor ? path.join(noticePackage, relative) : notices.mapping.get(relative);
        assert.ok(src && path.isAbsolute(src), 'Missing source for selected Windows notice');
        await noLinks(src);
        const bytes = await readFile(src);
        assert.equal(sha256(bytes), hash);
        await save('notices/text/' + hash + '.txt', bytes);
    }
    if (!donor) await notices.stable();
    payload.sort(sortBy('path'));
    const manifest = { schemaVersion: 2, executableFlavor:build.executableFlavor, purpose: PURPOSE, generatedBy: 'scripts/package-rust-native-only.mjs', target: TARGET, sourceCommit: gitHead, sourceFingerprint: build.sourceFingerprint,
        originalReceiptSha256, buildReceiptSha256: sha256(proof), noticeIndexSha256: pin.indexSha256, artifactFingerprint: fingerprint(payload), files: payload };
    const manifestBytes = json(manifest), manifestRecord = record('manifest.json', manifestBytes);
    await writeFile(path.join(stage, 'manifest.json'), manifestBytes, { flag: 'wx' });
    const allFiles = [...payload, manifestRecord];
    await checkDirectories(stage, allFiles);
    assert.deepEqual(await inventory(stage), allFiles.map(f => f.path).sort());
    for (const file of allFiles) {
        assert.deepEqual(await fileRecord(path.join(stage, file.path), file.path), file);
    }
    const payloadBytes = payload.reduce((n, f) => n + f.bytes, 0);
    // Require the assembled executable itself to accept exactly the package whose
    // bytes were read above, before making the completed directory visible.
    const { stdout } = await run(path.join(stage, 'MuseBenchPilot.exe'), ['--validate-package', '--expected-manifest-sha256', manifestRecord.sha256], { cwd: stage, windowsHide: true, timeout: 60000, maxBuffer: 65536 });
    const validated = JSON.parse(stdout);
    assert.equal(validated.executableFlavor,build.executableFlavor);
    assert.equal(validated.manifestSha256, manifestRecord.sha256);
    assert.equal(validated.executableSha256, build.executable.sha256);
    assert.equal(validated.sourceCommit, gitHead);
    assert.equal(validated.sourceFingerprint, build.sourceFingerprint);
    assert.equal(validated.payloadFiles, payload.length);
    assert.equal(validated.payloadBytes, payloadBytes);
    await assertCleanContinuationSource(sourceRoot, gitHead);
    // The just-exited Windows validator or a scanner can briefly keep the PE
    // mapped. Retry only this final same-volume move, preserving the exact stage.
    const renameDeadline = Date.now() + 5000;
    for (;;) {
        await assert.rejects(lstat(destination), { code: 'ENOENT' });
        try {
            await rename(stage, destination);
            break;
        } catch (error) {
            // Windows can report EPERM while an exited validator's image is
            // still mapped. The destination must still be absent on each retry.
            const transient = error.code === 'EBUSY' || (process.platform === 'win32' && error.code === 'EPERM');
            if (!transient || Date.now() >= renameDeadline) throw error;
            await new Promise(resolve => setTimeout(resolve, 150));
        }
    }
    return { directory: destination, sourceCommit: gitHead, manifestSha256: manifestRecord.sha256, executableSha256: build.executable.sha256, executableFlavor:build.executableFlavor, standaloneGraph:build.standaloneGraph,
        files: payload.length, payloadBytes, windowsPackages: index.packages.length, uniqueNotices: sources.size, sdkComponents: index.sdk.length };
}
if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) {
    const options = {}, keys = { '--source-root': 'sourceRoot', '--build-receipt': 'buildReceipt', '--notice-package': 'noticePackage', '--notice-manifest-sha256': 'noticeManifestSha256', '--supplemental-licenses': 'supplementalLicenses', '--destination': 'destination' };
    for (let i = 2; i < process.argv.length; i += 2) {
        const key = keys[process.argv[i]];
        if (!key || options[key] || !process.argv[i + 1])
            throw Error('Invalid native-only package argument.');
        options[key] = process.argv[i + 1];
    }
    console.log(JSON.stringify(await packageNativeOnly(options), null, 2));
}
