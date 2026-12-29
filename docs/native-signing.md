# Code signing policy

MuseBench is applying to the [SignPath Foundation](https://signpath.org/) for free signing of its open-source Windows builds through [SignPath.io](https://signpath.io/). The application is pending. Current native previews are unsigned. A build from GitHub Actions is not a signed release.

## Responsibility

[Fahad Arfin](https://github.com/FahadArfin) maintains the project, reviews contributions and is responsible for approving releases. Changes submitted by other contributors must be reviewed before inclusion. The maintainer must review the build scripts, dependency changes, source revision and release evidence before manually approving each signing request.

## Release verification

The [native workflow](../.github/workflows/native.yml) builds the standalone Windows app from a pinned revision. Only optimized packages with passing checks for that revision are eligible for release. Development packages, user profiles and credentials are excluded. Verify the Windows publisher, signature, package identity and hashes, and test installation and upgrade with a disposable profile before publication. Check the downloaded assets against the approved build.

If approved, certificates will be issued in the Foundation's name. We will identify signed releases and their publisher on the release page. Report suspected unauthorized builds through the [project's security page](https://github.com/FahadArfin/MuseBench/security). Do not include private keys, session data or personal files.

See [privacy and local data](native-privacy.md).
