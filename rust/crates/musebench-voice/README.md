# MuseBench Voice

This is a single-instance Rust service for an operator-funded voice pilot. It has its own Cargo lockfile so the desktop package never links the server or its provider credentials. Build it separately. The service has no Muse Code credentials, chat endpoint, subscription lookup or access to user workspaces.

## Account flow

1. In a configured desktop build, choose **Sign in for voice** from the microphone, waveform or account screen. Compare the displayed code with the browser before continuing with Facebook. A request expires after five minutes.
2. Facebook returns to the server. The server binds the one-use OAuth state to the same browser using a Secure, HttpOnly cookie. It exchanges the code and reads the app-scoped user ID. It does not retain the Facebook access token.
3. The desktop exchanges its private device code once for a voice-only session valid for 30 days. It saves the session in Windows Credential Manager under the profile and service hostname. The service stores token hashes. Return to the composer and click the microphone for an editable draft or the waveform for a conversation. First use can require headphone confirmation. Completing login never starts the microphone in the background.
4. Disconnect in voice settings to drop the local credential and request server revocation. If the service is offline, server revocation can fail and the session remains valid until expiry. Active streams recheck authorization every two seconds.

A saved personal voice key has priority. Remove that key in Voice settings to switch to hosted sign-in. Autocomplete and other API products cannot use the relay. If the user enables talking to a connected Code agent, voice processing uses the relay and **agent turns still use their existing Code plan**.

## Operator configuration

Use a dedicated Meta Model API project and a dedicated server key. The service operator pays Meta for voice and transcription. Do not set META_API_KEY or MODEL_API_KEY globally on desktops. Never put service secrets in desktop build variables or in source control.

Register Facebook Login for the app and configure the exact valid OAuth redirect URI `https://voice.example.com/auth/facebook` with your real hostname. The backend uses Graph v24.0. Test with a registered app user before opening access. See [Facebook Login](https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow/) and [Meta Model API authentication](https://dev.meta.ai/docs/authentication).

| Server variable | Value |
|---|---|
| MUSEBENCH_VOICE_ORIGIN | Public HTTPS origin with lowercase DNS name, no trailing slash or path |
| VOICE_FACEBOOK_APP_ID | Facebook Login app ID |
| VOICE_FACEBOOK_APP_SECRET | App secret from the server secret manager |
| VOICE_META_API_KEY | Dedicated Model API key from the server secret manager |
| VOICE_DATABASE | Absolute path on a persistent volume writable only by the service |
| VOICE_USER_DAILY_SECONDS | Daily per-account allowance, e.g. 3600, minimum 1200 |
| VOICE_TOTAL_DAILY_SECONDS | Daily service-wide allowance, e.g. 36000, at least the account allowance |
| PORT | Loopback port, default 8080 |

From this directory run `cargo build --release --locked` and run the resulting `musebench-voice` binary with the above environment. Serve behind a same-host HTTPS reverse proxy with WebSocket upgrades, request-body limits, connection limits and per-IP throttling. Disable request query, cookie, Authorization, body and audio logging. Allow up to 29 MB for recordings, and upgrade timeouts above 600 seconds. GET /health returns 204 for a running process. It does not check the providers.

For the **desktop build**, set only `MUSEBENCH_VOICE_ORIGIN` to the same HTTPS origin before building the standalone package using the repository instructions. This is compile-time configuration. Without it the app retains the personal-key flow. Rebuild for a hostname change.

## Limits and rollout

Each authenticated request reserves 600 seconds before upstream use. Each user can run two requests at once. A stream bills elapsed time with a two-second buffer, capped at the reservation. Final recordings count separately by rounded-up PCM duration. A crash retains the full reservation. Limits reset at midnight UTC by request start. A user with under 600 seconds remaining cannot start another request. These are usage safeguards, not dollar caps. Set an independent provider spending limit and monitor actual charges.

The service keeps hashed app-scoped IDs, session and pairing records, and time-based usage in SQLite. Cleanup runs on new device requests. Audio and transcripts pass through the relay to Meta and are not written to the service database. Desktop transcript preferences remain independent. The service allows 60 new sign-in requests per minute globally. Before public rollout, validate the real OAuth callback, provider access, abuse controls, privacy disclosures, account deletion process and load handling. Multiple replicas require shared transactional storage and coordinated limits.

## Verification

Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings` here. Offline tests substitute the Facebook identity result. An ignored paid test starts a loopback relay with an in-memory account. Supply MB_TEST_KEY_FILE as a private key file path, MB_TEST_WAV as a synthetic clip mentioning a blue button, and MB_TEST_CALL_WAV as a synthetic question asking for two plus two. Use short mono PCM16 24 kHz WAV files. Run `cargo test --locked paid_voice_relay -- --ignored` only with authorization for API charges. This test does not exercise browser login, public TLS or physical audio devices.
