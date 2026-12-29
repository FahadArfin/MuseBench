# Triage of the full101 Cargo log

From the repository root, run `python scripts/rust-migration/triage-test-log.py rust/target/full101.log` with Python 3.9+ and the local UTF-8 capture. This offline report requires Cargo's standard captured test output, rerun hints and failed-target footer. It checks every outer target count. The log is local and can contain private paths and fixture text.

25 targets, 1503 failures, 473 distinct tests, 1030 repeats, 10 nested failures excluded
| Failure signature | Failures | Distinct | Repeats |
| --- | ---: | ---: | ---: |
| Host launch rejected | 1090 | 172 | 918 |
| Missing archived JS import | 141 | 141 | 0 |
| Missing MUSEBENCH_LG_BASE | 64 | 64 | 0 |
| Host or service timeout | 50 | 8 | 42 |
| Pinned Node spawn path missing | 45 | 13 | 32 |
| Original fixture exit or missing output | 38 | 38 | 0 |
| Missing editor progress | 14 | 2 | 12 |
| Nested host child failed | 10 | 4 | 6 |
| Pending poll race / missing response | 9 | 1 | 8 |
| History snapshot still present | 7 | 1 | 6 |
| Work refresh read count | 7 | 1 | 6 |
| Missing CARGO_TARGET_DIR | 6 | 6 | 0 |
| Missing MUSEBENCH_LG_NODE | 4 | 4 | 0 |
| Unexpected test binary directory | 3 | 3 | 0 |
| Missing Node package | 2 | 2 | 0 |
| Missing Windows Job helper | 2 | 2 | 0 |
| Artifact validation stage | 1 | 1 | 0 |
| CSV error parity | 1 | 1 | 0 |
| Document HTML parity | 1 | 1 | 0 |
| Document image height | 1 | 1 | 0 |
| File retention rejection | 1 | 1 | 0 |
| Legacy save outcome | 1 | 1 | 0 |
| Missing MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT | 1 | 1 | 0 |
| Motion chart validation parity | 1 | 1 | 0 |
| SDK interop fixture exit | 1 | 1 | 0 |
| Unsupported project rebind | 1 | 1 | 0 |
| Unsupported project text edit | 1 | 1 | 0 |

Distinct counts use the panic source filename and qualified test name. Seven desktop integration targets compile overlapping suites. For example, the same 70 tests in code_context.rs fail 490 times. The ten failing child summaries belong to seven malformed-pipe and three process-fence parent failures already counted above.

## Evidence and next checks

- The pinned Node executable at `artifacts/rust-migration/runtime-download/node.exe`, `native/bin/MuseBenchJob.exe` and `src/compat/rust-host.mjs` were absent in the examined checkout. Host failures share these dependencies. The rejection and timeout messages alone cannot identify which check failed.
- Of the 141 missing file imports, 82 name `src/controller/index.mjs` and 25 name `src/work/index.mjs`. The two captured package errors name `@modelcontextprotocol/sdk` and `js-yaml`. An additional `@muse-code/sdk` diagnostic appears outside the SDK interop panic. The other original fixture exits and empty responses need their own stderr to confirm a cause.
- Launch guard fixtures also require absolute paths for the pinned helper and broker fixture and the expected helper hash. Use the original verified fixture inputs. Setting the target directory variable alone cannot fix the three schedule tests that found an executable under `out` instead of `deps`.
- Investigate independent assertions separately. Work reads were 1 versus 2, document image height was 288 versus 300, and artifact validation stopped at build before identity. Parity cases were `csv-errors-118`, `compat-render-document` and `motion-review-array-like-charts-11`. The report groups observed failures and does not establish whether they predate a change.

## Follow-up on Rust 1.101.0

The follow-up targeted the 473 distinct failing cases. It did not rerun all 25 targets end to end. Cargo built the standalone test binaries in batches. Each distinct case ran in a representative target using the crate as the working directory. Focused platform retries used the standalone-image feature. One parallel test host exited during the project interruption test. The interruption case passed in isolation and the unfinished cases were retried individually.

**425 passed, 48 still failed.** Three added checks for inventory validation and chat history buffer reuse also passed. The four Python fixture-tool tests passed separately. This is a local result, with no release or CI claim.

| Remaining group | Cases | Evidence |
| --- | ---: | --- |
| Launch guard | 35 | Historical helper and broker input failures, a gated helper exit and a Windows GUID-path failure. Some nested owner failures belong to the same outer case. |
| Artifact validation | 5 | Historical helper build receipt and pinned measurement source closure unavailable. |
| Ordinary profile | 6 | Timeline gain mismatch, checkpoint contents, new-chat model default, export recovery, missing Electron runtime for the scheduler oracle, fork outcome mismatch. |
| Audio waveform | 1 | Requires the verified media package with FFmpeg and FFprobe. |
| Workflow service | 1 | The operation request map remained populated after polling. |

To stage optional comparison sources in a clean disposable checkout, run
`python -B scripts/rust-migration/compat-fixtures.py stage` and then
`python -B scripts/rust-migration/compat-fixtures.py dependencies`.
Use `python -B scripts/rust-migration/compat-fixtures.py cleanup` after testing.
These commands require the archived Git objects locally and do not reconstruct historical signed or pinned executable inputs. The local investigation started with 390eb374 and supplemented missing readers and exports from later revisions. The tool pins de210cc7 to include these inputs together. Set an absolute CARGO_TARGET_DIR. Use an external disposable directory for MUSEBENCH_PROJECT_IMPORT_FIXTURE_BASE outside the protected checkout path. No production guards were relaxed to run this batch.

## Local packaged benchmark

Compared standalone Windows builds 8f32e5f0 and 1a5bcbe2 with Rust 1.101.0. The script validates executable hashes, alternates order and excludes one warmup per build. The timer runs from process creation to detection of a visible main-sized window on a private desktop. It excludes the shortcut launcher and does not measure first paint or account readiness.

| Median window time | Previous | Candidate | Reduction |
| --- | ---: | ---: | ---: |
| Fresh profile, 7 pairs | 388.00 ms | 255.60 ms | 34.1% |
| Reopen disposable profile, 5 pairs | 334.89 ms | 272.05 ms | 18.8% |
| Fresh profile under heavier load, 21 pairs | 786.13 ms | 508.77 ms | 35.3% |

The 250 ms median goal remains open. Initial sampling used a 5 ms polling interval. The larger run used 1 ms polling, with 18 pairs plus 3 after a transient WebView2 lock during disposable profile cleanup. The script now retries that cleanup. Other applications were active throughout. Only the first batch measured idle memory after two seconds. Main-process median private memory went from 123.50 to 123.26 MiB and working set from 71.87 to 72.91 MiB. This does not show a material idle memory improvement.

The native debug history probe retained 600 of 10,000 rows. After compilation, private bytes increased by 13.0 MiB from baseline through scrolling. Applying 250 pages took 11.54 ms median and 16.72 ms p95 per page. Across 120 samples, paced scroll callbacks were 58.83 ms median and 92.21 ms p95. These are debug callback intervals including pacing, not GPU timings. There is no comparable prior history trace to claim an improvement.

Run `python -B scripts/rust-migration/benchmark-native-startup.py BASE_DIR CANDIDATE_DIR --runs 7 --idle-seconds 2` and add `--returning` to measure reopen. Use `verify-native-chat.py TEST_EXE SHA256 --history-benchmark` with the standalone desktop test executable for the debug history trace.

## Follow-up on the 48 remaining cases (62fc33fc)

The standalone Rust 1.101 test batch ran with one Cargo job. The 48 previously failing tests ran by exact name in isolated processes. 42 passed initially. Two more passed after configuring the independent pending-transfer peer in place of the normal broker. The nine additional history and prompt timeline checks also passed. This accounts for 469 of the original 473 distinct cases across the two targeted passes. It does not imply that a fresh full-workspace run passes.

The Windows fixtures require the archived compatibility inputs. Run the preparation tools outside the production package. See `build-artifact-probes.py` and `build-launch-guard-probes.py` under scripts/rust-migration. The rebuilt helper has a separate test digest. The pending-transfer peer supplies a suspended process for ownership checks. Neither can authorize a production launch.

Four cases remain open.

- production_helper_pins_accept_current_repository_build requires the historical Windows helper and its original receipt. The rebuilt fixture has a different digest.
- packaged_same_arc_survives_unjoined_writer and packaged_same_arc_through_real_owner_normal_cleanup reach launch_packaged_identity_for_test, which always returns Rejected. The identity and handle accessors are also unimplemented. These require a real test transport and lifetime checks.
- original_held_node_path_stays_suspended_until_verified_and_mismatch_never_resumes observed one active Job process when it expected zero, including on an isolated retry. Waiting for process exit alone did not establish that the Job had drained.

### Paired benchmark against 1a5bcbe2

The native package validator accepted all 399 payload files after Windows blocked the staging rename and the validated directory was copied intact. The old and new standalone executables were measured in alternating order with warmups excluded. Visibility means the first visible native window. It does not measure interactive readiness.

| Metric | Previous | Candidate |
| --- | ---: | ---: |
| Fresh median, 9 pairs | 332.02 ms | 312.16 ms |
| Returning median, 7 pairs | 245.83 ms | 235.14 ms |
| Fresh working set after 2 s | 75.41 MiB | 70.51 MiB |
| Fresh private after 2 s | 121.30 MiB | 121.08 MiB |
| Apply history page, median | 10.94 ms | 0.82 ms |
| Apply history page, p95 | 18.79 ms | 1.19 ms |
| Scroll interval, median | 51.30 ms | 38.03 ms |
| Scroll interval, p95 | 69.63 ms | 60.58 ms |
| History private growth | 11.53 MiB | 8.70 MiB |

Only the returning median was under 250 ms. Both builds varied substantially between launches. Idle private memory was nearly unchanged. History results average two separate runs per debug executable in old/new/new/old order, retaining 600 of 10,000 rows with 250 page samples and 120 paced callbacks per run. Scroll intervals include pacing. They do not measure GPU frame time. Private growth is the difference between the baseline and the end of scrolling.

The standalone debug desktop checks for background navigation, keyboard input, reload, and welcome all passed using disposable profiles and fixture replies.

## Windows follow-up and fresh startup (9d38f785)

The Rust 1.101 batch used one Cargo job at a time, with a platform test executable followed by a standalone release executable. The 13 targeted platform tests passed. No full-workspace rerun was performed.

- Both packaged owner tests now exercise the real Job handoff and retain the original package handles through normal cleanup and an unjoined writer. The mismatched and rewrapped package tests also passed.
- The suspended Node test now closes the exited child's handles before waiting up to five seconds for the active count and PID list to drain. Both the successful and rejected launch paths passed.
- The previous repository helper case was split into historical pin and receipt checks and a package validation test with the explicit rebuilt fixture. The rebuilt package passed under its independent test pin and was rejected under production pins. The original pilot helper binary and receipt were unavailable, so original binary acceptance remains unverified. The historical positive path still requires those inputs when the rebuild fixture is absent.
- New workspace parity and collision protection passed. The private empty SQLite stage now flushes after close before sealed readback and publication. Existing databases keep their usual synchronization. Image tampering and extra inventory entries were rejected.

The Windows packager encountered a busy staging directory on final rename. The intact package was copied and the native validator verified the manifest, build identity and all 399 payload files at the destination.

### Startup benchmark

Alternating packaged builds with one excluded warmup per build. Time is process launch to the first visible main window on a private Windows desktop. This does not measure first interactive paint. The baseline was remeasured in the same session because system load varies.

| Metric | 62fc33fc | 9d38f785 |
| --- | ---: | ---: |
| Fresh median, 15 pairs | 240.94 ms | 224.09 ms |
| Fresh under 250 ms | 9/15 | 12/15 |
| Fresh maximum | 1010.20 ms | 328.57 ms |
| Returning median, 9 pairs | 204.51 ms | 192.87 ms |
| Fresh working set after 2 s | 74.03 MiB | 70.03 MiB |
| Fresh private after 2 s | 121.06 MiB | 121.07 MiB |

Run benchmark-native-startup.py with both directories and --runs 15 --idle-seconds 2 for fresh profiles, then --runs 9 --idle-seconds 1 --returning for reopen. The fresh median met the 250 ms goal. The three slower launches measured 252.67, 256.81 and 328.57 ms.
