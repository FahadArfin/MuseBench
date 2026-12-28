import { resolve } from 'node:path';
import { buildDevelopmentPackage } from '../package-rust-native-only.mjs';

if (process.env.GITHUB_ACTIONS !== 'true' || process.env.CARGO_PROFILE_RELEASE_OPT_LEVEL !== '0')
    throw new Error('Development runner only');
const result = await buildDevelopmentPackage({
    destination: resolve(process.env.RUNNER_TEMP, 'preview'),
    supplementalLicenses: resolve('artifacts/rust-migration/supplemental-licenses'),
});
console.log(JSON.stringify(result));
