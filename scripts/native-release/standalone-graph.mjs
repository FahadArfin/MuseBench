import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { shaderDepInfoInputs, sha256 } from '../rust-pilot-artifact.mjs';

const requiredDesktop = ['main.rs','standalone_entry.rs','ordinary_entry.rs','ordinary_payload.rs','ordinary_startup_view.rs','ordinary_startup_cli.rs'];
const excludedDesktop = ['work_pdf_helper.rs','hybrid_entry.rs','continuation_shell.rs','editor_runtime.rs','personal_runtime.rs','personal_scripts.rs','personal-script-manifest.json','webview.rs','ordinary_code_actor.rs','ordinary_code_view.rs'];
const legacyScripts = ['continuation_editor.js','continuation_measurement_editor.js','continuation_measurement_personal.js','continuation_personal.js','native_work_golden.js'];
const playbackPath = 'rust/crates/musebench-core/src/work/artifact_site_assets/playback.js';
const sidebarPath = 'rust/crates/musebench-desktop/src/ordinary_meta_rail.js';
const sidebarSha256 = 'aab3943d0d425ff6084906ed450a6422a5c9b180e6c2a7df441d5f9cad5a2c99';
const playbackSha256 = '21b4dee0eaaa4d7e980bacf1713721b43b66bd32b8a7e6df9cb22f980d1a32a5';

const printModule = 'work_pdf_render.rs';
const printCaller = 'work_document_export.rs';
const printLayout = 'work_pdf_layout.rs';
const printStream = 'work_pdf_stream.rs';
const printHelperFlag = '--native-work-pdf-helper';
const printBodyMarker = "const pages = Array.from(document.querySelectorAll('.page'));";
const printSources = {
    [printModule]: '4403406920bd4b031b2401f01a543f3c5f3e483bb6944a2503f868b118381939',
    [printCaller]: '3712aaba68ebeb4de3b0ed1c8cf4f868a7a486985c8acfb5b697d7f350dd2e14',
    [printLayout]: 'e5f2294ebc1c039934a6cb145738f68cc9f416f0f4d888110606110d2f7afef2',
    [printStream]: 'edb99f952c47d522df85a109e099bb33a2f9d58b34ed4362ba7dd1af4afd2a53',
};
const printMarkers = [
    {source: printCaller, text: 'Windows print thread unavailable', encoding: 'utf8'},
    {source: printModule, text: 'PDF script policy unavailable', encoding: 'utf8'},
    {source: printLayout, text: 'DOMSnapshot.captureSnapshot', encoding: 'utf16le'},
    {source: printStream, text: 'WebView2 PDF exceeds output limit', encoding: 'utf8'},
];

const wryBridge = "Object.defineProperty(window, 'ipc', { value: Object.freeze({ postMessage: s=> window.chrome.webview.postMessage(s) }) });";

export function inspectWryHostIpc(cargoOutput, executable, standalone) {
    const selected = cargoOutput.filter(row => row.reason === 'compiler-artifact' && row.target.name === 'lb_wry');
    assert.equal(selected.length, 1, 'Expected a single resolved Wry library for all desktop callers');
    const [library] = selected;
    assert.ok(library.package_id.endsWith('/rust/vendor/lb-wry-0.53.3#lb-wry@0.53.3'), 'Wrong Wry source');
    const disabled = library.features.includes('windows-no-host-ipc');
    assert.equal(disabled, standalone, 'Wry IPC build feature differs from the requested desktop flavor');
    const utf8Offset = executable.indexOf(Buffer.from(wryBridge));
    const utf16Offset = executable.indexOf(Buffer.from(wryBridge, 'utf16le'));
    if (standalone) {
        assert.ok(utf8Offset < 0 && utf16Offset < 0, 'Wry host IPC bootstrap present in the standalone executable');
    } else {
        assert.ok(utf8Offset >= 0, 'Compatibility executable lost its Wry host IPC bootstrap');
    }
    return { version: '0.53.3', compiledWithoutHostIpc: disabled, scriptBytes: Buffer.byteLength(wryBridge),
        scriptSha256: sha256(wryBridge), utf8Offset, utf16Offset };
}

// The source pins describe the exact reviewed native print path. The compiled
// dependency graph and distinct PE markers establish that these owners entered
// the standalone build; they do not simulate runtime layout or browser behavior.
export async function inspectNativePrint(desktop, local, executable) {
    assert.ok(!local.includes('work_pdf_helper.rs'), 'Compatibility PDF helper in standalone source graph');
    for (const encoding of ['utf8', 'utf16le']) {
        assert.ok(!executable.includes(Buffer.from(printHelperFlag, encoding)), 'Legacy PDF helper dispatch in standalone executable');
        assert.ok(!executable.includes(Buffer.from(printBodyMarker, encoding)), 'Legacy PDF readiness script in standalone executable');
    }
    const sources = {};
    for (const [name, expectedSha256] of Object.entries(printSources)) {
        assert.ok(local.includes(name), 'Missing native print source ' + name);
        const source = (await readFile(path.join(desktop, name), 'utf8')).replaceAll('\r\n', '\n');
        assert.equal(sha256(source), expectedSha256, 'Unreviewed native print source ' + name);
        sources[name] = source;
    }
    const renderer = sources[printModule], caller = sources[printCaller];
    const layout = sources[printLayout], stream = sources[printStream];
    assert.ok(caller.includes('crate::work_pdf_render::print_document(&temp.path, html, range)'));
    for (const policy of ['.without_host_ipc()', '.SetIsScriptEnabled(false)',
        '.SetIsWebMessageEnabled(false)', '.SetAreHostObjectsAllowed(false)',
        '.SetAreDefaultScriptDialogsEnabled(false)', '.with_clipboard(false)',
        '.with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)',
        '.with_download_started_handler(|_, _| false)',
        '.AddWebResourceRequestedFilterWithRequestSourceKinds(',
        '.add_FrameNavigationStarting(', 'COREWEBVIEW2_PERMISSION_STATE_DENY',
        'crate::work_pdf_layout::inspect(', 'crate::work_pdf_stream::print_loaded_restricted_view(']) {
        assert.ok(renderer.includes(policy), 'Missing reviewed native print restriction ' + policy);
    }
    assert.ok(!renderer.includes('.SetIsScriptEnabled(true)'));
    assert.ok(layout.includes('w!("DOMSnapshot.captureSnapshot")') && !layout.includes('Runtime.evaluate'));
    assert.ok(stream.includes('view.PrintToPdfStream('));
    assert.ok(renderer.includes('crate::work_pdf_stream::tagged_print('));
    for (const method of ['Page.printToPDF', 'IO.read', 'IO.close', 'generateTaggedPDF']) {
        assert.ok(stream.includes(method), 'Missing tagged PDF protocol step ' + method);
    }
    assert.ok(!stream.includes('Runtime.evaluate'));
    const linkedMarkers = printMarkers.map(({source, text, encoding}) => {
        const bytes = Buffer.from(text, encoding), executableOffset = executable.indexOf(bytes);
        assert.ok(executableOffset >= 0, 'Missing compiled native print marker ' + source);
        return {source, encoding, bytes: bytes.length, sha256: sha256(bytes), executableOffset};
    });
    return {
        purpose: 'script-disabled native WebView2 PDF rendering and read-only layout snapshot',
        path: 'rust/crates/musebench-desktop/src/' + printModule,
        caller: 'rust/crates/musebench-desktop/src/' + printCaller,
        sources: Object.entries(printSources).map(([name, sourceSha256]) => ({path: 'rust/crates/musebench-desktop/src/' + name, sourceSha256})),
        scriptEnabled: false, layoutProbe: 'DOMSnapshot.captureSnapshot', linkedMarkers,
        excludedCompatibilityFlag: printHelperFlag, excludedLegacyReadinessScript: true,
    };
}

async function inspectDocumentPlayback(sourceRoot, inputs, executable) {
    const scripts = inputs.filter(name => /\.(?:[cm]?js|jsx|ts|tsx|asar)$/i.test(name));
    const file = path.join(sourceRoot, playbackPath);
    if (!scripts.length) {
        const bytes = await readFile(file).catch(error => {
            if (error.code === 'ENOENT') return null;
            throw error;
        });
        assert.ok(!bytes || !executable.includes(bytes), 'Linked document playback missing from compiler inputs');
        return null;
    }
    assert.deepEqual(scripts, [file], 'Unexpected script input in the standalone Rust build');
    const raw = await readFile(file);
    const body = raw.toString('utf8').replaceAll('\r\n', '\n');
    assert.equal(sha256(body), playbackSha256, 'Work document playback content changed');
    const offset = executable.indexOf(raw);
    assert.ok(offset >= 0, 'Work document playback bytes absent from compiled executable');
    const original = await import(pathToFileURL(path.join(sourceRoot, 'src/shared/work-artifacts.mjs')));
    const kinds = ['dashboard', 'document', 'slides', 'motion'];
    for (const kind of kinds) {
        const html = original.renderArtifactHtml(original.demoArtifact(kind), {theme: 'light', exportMode: true});
        const matches = [...html.matchAll(/<script nonce="[a-f0-9]{32}">([\s\S]*?)<\/script>/g)];
        assert.equal((html.match(/<script\b/gi) ?? []).length, 1);
        assert.equal(matches.length, 1);
        assert.equal(matches[0][1], body, 'Work document playback differs from original ' + kind + ' export');
    }
    // Sites can display the saved index.html in its sandboxed document preview.
    return {path: playbackPath, purpose: 'inline playback in saved Work site documents',
        bytes: raw.length, sha256: sha256(raw), executableOffset: offset,
        documentScriptSha256: playbackSha256, originalExportKinds: kinds};
}

// This constant is compiled from Rust source and never appears as a .js
// entry in rustc dep-info. Report it independently of loose script inputs.
export async function inspectBrowserBoundary(desktop, local, executable) {
    const source = 'ordinary_session_browser_security.rs';
    assert.ok(local.includes(source), 'Missing session browser boundary owner');
    const rust = (await readFile(path.join(desktop, source), 'utf8')).replaceAll('\r\n', '\n');
    const match = rust.match(/const DOCUMENT_BOUNDARIES: &str = r#"([\s\S]*?)"#;/);
    assert.ok(match, 'Missing constant browser boundary script');
    assert.match(rust, /AddScriptToExecuteOnDocumentCreated\(\s*&HSTRING::from\(DOCUMENT_BOUNDARIES\)/,
        'Missing session browser restriction registration');
    const body = Buffer.from(match[1]);
    const hash = sha256(body);
    assert.equal(hash, 'af41b3398f92cbdb0bb2b5ffb82d551735512bcc81b28f7baa8adefe5428f4bf',
        'Review session browser clipboard and picker policy changes before updating its digest');
    const executableOffset = executable.indexOf(body);
    assert.ok(executableOffset >= 0, 'Browser boundary script missing from final executable');
    return {source, purpose: 'session browser clipboard and file picker restrictions',
        bytes: body.length, sha256: hash, executableOffset};
}

// The all-configuration source receipt includes test and hybrid inputs. For this
// executable the Cargo artifact record and rustc dep-info establish which
// desktop entrypoints actually compiled. Also inspect the final PE itself.
export async function inspectStandaloneBuild(sourceRoot, generated) {
    const output = generated.cargoOutput.text.trim().split(/\r?\n/).map(line => JSON.parse(line));
    const selected = target => output.filter(row => row.reason === 'compiler-artifact' && row.target.name === target);
    const binaries = selected('MuseBenchPilot');
    const platform = selected('musebench_platform');
    assert.equal(binaries.length, 1);
    assert.equal(platform.length, 1);
    assert.ok(binaries[0].features.includes('standalone') && platform[0].features.includes('standalone-image'));
    const exe = path.join(sourceRoot, generated.executable.path);
    const desktop = path.join(sourceRoot, 'rust/crates/musebench-desktop/src');
    const inputs = shaderDepInfoInputs(generated.finalDepInfo.text, exe);
    const normalized = inputs.map(name => path.resolve(sourceRoot, 'rust', name));
    const local = normalized.filter(name => name.startsWith(desktop + path.sep))
        .map(name => path.relative(desktop, name).split(path.sep).join('/')).sort();
    for (const file of requiredDesktop) assert.ok(local.includes(file), 'Missing native workspace input ' + file);
    for (const file of excludedDesktop) assert.ok(!local.includes(file), 'Compatibility input in standalone desktop ' + file);
    const executable = await readFile(exe);
    const wryHostIpc = inspectWryHostIpc(output, executable, true);
    const printProbe = await inspectNativePrint(desktop, local, executable);
    const sidebar = path.join(sourceRoot, sidebarPath);
    assert.equal(normalized.filter(input => input === sidebar).length, 1, 'Expected one Meta sidebar input');
    const raw = await readFile(sidebar);
    assert.equal(sha256(raw.toString('utf8').replaceAll('\r\n', '\n')), sidebarSha256, 'Review Meta sidebar changes before updating its digest');
    const executableOffset = executable.indexOf(raw);
    assert.ok(executableOffset >= 0, 'Meta sidebar bytes absent from compiled executable');
    const metaSidebar = {path: sidebarPath, sha256: sidebarSha256, bytes: raw.length, executableOffset};
    const playback = await inspectDocumentPlayback(sourceRoot, normalized.filter(input => input !== sidebar), executable);
    const browserBoundary = await inspectBrowserBoundary(desktop, local, executable);
    for (const name of legacyScripts) {
        const bytes = await readFile(path.join(desktop, name));
        assert.ok(bytes.length > 100 && !executable.includes(bytes), 'Legacy application script in final executable ' + name);
    }
    const personalManifest = await readFile(path.join(desktop,'personal-script-manifest.json'));
    assert.ok(JSON.parse(personalManifest).operations?.length && !executable.includes(personalManifest), 'Legacy Personal script templates in the standalone executable');
    return { schemaVersion: 1, entrypoint: 'standalone-workspace', cargoFeatures: binaries[0].features,
        desktopSourceCount: local.length, desktopSourceSetSha256:sha256(local.join('\n')),
        wryHostIpc, appScriptInputs: 1, metaSidebar,
        appScriptInputsScope: 'standalone script files in compiler inputs excluding saved document playback',
        browserBoundary, nativePrintRenderer: printProbe, ...(playback ? {documentPlayback: playback} : {}),
        legacyScriptBodiesAbsent: legacyScripts, personalScriptManifestAbsent:true };
}
