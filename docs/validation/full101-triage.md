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
