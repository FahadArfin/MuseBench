const packageKey = item => [item?.name, item?.version, item?.source].join('\0');
const resultKey = item => [item?.name, item?.version].join('\0');
const nonempty = value => typeof value === 'string' && value.trim().length > 0;
function unique(items, key, label) {
  if (!Array.isArray(items) || items.length > 5000) throw Error(`Invalid supplemental ${label} list.`);
  const result = new Map();
  for (const item of items) {
    if (!item || !nonempty(item.name) || !nonempty(item.version)) throw Error(`Invalid supplemental ${label} identity.`);
    const id = key(item);
    if (result.has(id)) throw Error(`Duplicate supplemental ${label} identity.`);
    result.set(id, item);
  }
  return result;
}
function sameMembership(actual, expected, label) {
  if (actual.size !== expected.size || [...expected.keys()].some(key => !actual.has(key))) throw Error(`Supplemental ${label} membership differs from authoritative inventory.`);
}

// Expected identities come from a separately bound corpus/selection or a code-fixed
// discovery inventory. They must never be inferred from the manifest being checked.
export function assertSupplementalCoverage(manifest, { expectedPackages, expectedSdkComponents, scope } = {}) {
  if (!manifest || scope !== undefined && manifest.scope !== scope) throw Error('Supplemental coverage scope mismatch.');
  const expected = unique(expectedPackages, packageKey, 'expected package');
  const packages = unique(manifest.packages, packageKey, 'package');
  sameMembership(packages, expected, 'package');
  const expectedSdk = unique(expectedSdkComponents, resultKey, 'expected SDK');
  const sdkResults = unique(manifest.sdkResults, resultKey, 'SDK result');
  const components = unique(manifest.sdkComponents, resultKey, 'SDK component');
  sameMembership(sdkResults, expectedSdk, 'SDK result');
  const derived = [];
  let collected = 0;
  for (const [id, pkg] of packages) {
    const identity = expected.get(id);
    if (!nonempty(pkg.source) || pkg.checksum !== identity.checksum || !Array.isArray(pkg.files)) throw Error('Supplemental package identity/files differ from authoritative inventory.');
    if (pkg.status === 'collected-exact-revision-notices' || pkg.status === 'collected-reviewed-license-only-successor') {
      if (!pkg.files.length || pkg.reason !== undefined) throw Error('Supplemental collected package has contradictory files/reason.');
      collected++;
    } else if (pkg.status === 'unresolved') {
      if (pkg.files.length || !nonempty(pkg.reason)) throw Error('Supplemental unresolved package has contradictory files/reason.');
      derived.push({ name: pkg.name, version: pkg.version, reason: pkg.reason });
    } else throw Error('Unsupported supplemental package status.');
  }
  const expectedCollectedSdk = new Map();
  for (const [id, result] of sdkResults) {
    if (result.status === 'collected-versioned-sdk-notice') {
      const component = components.get(id);
      if (result.reason !== undefined || !component || component.status !== result.status || !Array.isArray(component.files) || !component.files.length || !component.sourceDocument) throw Error('Supplemental collected SDK has contradictory status/files.');
      expectedCollectedSdk.set(id, component);
    } else if (result.status === 'unresolved') {
      if (components.has(id) || !nonempty(result.reason)) throw Error('Supplemental unresolved SDK has contradictory component/reason.');
      derived.push({ name: result.name, version: result.version, reason: result.reason });
    } else throw Error('Unsupported supplemental SDK result status.');
  }
  sameMembership(components, expectedCollectedSdk, 'collected SDK component');
  const unresolved = unique(manifest.unresolved, resultKey, 'unresolved');
  const derivedMap = unique(derived, resultKey, 'derived unresolved');
  sameMembership(unresolved, derivedMap, 'unresolved');
  for (const [id, item] of unresolved) if (item.reason !== derivedMap.get(id).reason) throw Error('Supplemental unresolved reason differs from validated result.');
  const complete = derived.length === 0;
  if (typeof manifest.complete !== 'boolean' || manifest.complete !== complete) throw Error('Supplemental complete flag contradicts validated coverage.');
  return { packages: packages.size, collected, unresolved: derived, complete, sdkComponents: components.size };
}

export function selectedMissingPackagesFromCorpus(corpus, { lockSha256, selectedPackages } = {}) {
  if (!corpus || corpus.schemaVersion !== 1 || corpus.scope !== 'all-target-resolved-metadata' || corpus.lockSha256 !== lockSha256) throw Error('Supplemental bound corpus scope/lock mismatch.');
  const packages = unique(corpus.packages, packageKey, 'corpus package');
  const missing = unique(corpus.missingTexts, packageKey, 'corpus missing package');
  const derivedMissing = new Map();
  for (const [id, pkg] of packages) {
    if (!Array.isArray(pkg.files)) throw Error('Supplemental corpus package files are invalid.');
    if (!pkg.files.length) derivedMissing.set(id, pkg);
  }
  sameMembership(missing, derivedMissing, 'corpus missing package');
  const selected = unique(selectedPackages, packageKey, 'selected package');
  for (const [id, pkg] of selected) {
    const entry = packages.get(id);
    if (!entry || entry.checksum !== pkg.checksum) throw Error('Supplemental corpus differs from independent selected package identity.');
  }
  return [...missing].filter(([id]) => selected.has(id)).map(([id]) => {
    const pkg = packages.get(id);
    return { name: pkg.name, version: pkg.version, source: pkg.source, checksum: pkg.checksum };
  });
}
