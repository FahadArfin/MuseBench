# Native MuseBench

- Work in the Rust workspace with the standalone feature. Keep changes local until publication is explicitly requested.
- Use disposable profiles. Do not install, close, restart or modify the installed app or its profile without a separate user request.
- Batch relevant checks. Follow the workspace commands in README.md. Do not repeat passed checks without relevant changes or new concerns.
- A source push is not a release. A release requires passing GitHub CI for the exact candidate, validated installer and updater assets, package launch verification and asset/commit verification. Never repurpose the archived Electron release workflow for native updates.
- The archived Electron repository retains the original Electron release and verification policy.
