"""Summarize captured cargo test --no-fail-fast output without printing fixture data."""

import argparse
from collections import Counter, defaultdict
from pathlib import Path
import re


BLOCK = re.compile(r"^---- (.+) stdout ----\n([\s\S]*?)(?=^---- .+ stdout ----|^failures:)", re.M)
PANIC = re.compile(r"panicked at (.*?):(\d+):\d+:\n(.*)")
RESULT = re.compile(r"^test result: FAILED\. \d+ passed; (\d+) failed;.*\n\n"
                    r"error: test failed, to rerun pass `[^`]+`", re.M)
NODE_SPAWNS = {"code_activity", "host_history_paired_tests", "host_lifecycle",
               "measurement_bootstrap_protocol", "retained_site_preview"}
TARGET_DIR = {
    "audio_waveform.rs", "slides_presenter_pixels.rs", "work_video_preview_audio_test.rs",
    "work_video_playback_test.rs", "work_presenter.rs",
}
# These fixtures run a Node oracle and assert only its status or first response.
# Child stderr may be inherited and interleaved, so never infer the missing import.
ORACLES = set("""
chat_transcript_parity ordinary_sites_edit ordinary_startup_customize
ordinary_envelope_test ordinary_finance_summary_test native_update_local_feed_test
native_updates_test closed_msp_primary_tool_rows closed_exec_retention closed_recent_context
closed_code_queue_test closed_msp_queue_send_test closed_discovery_preview_test
ordinary_control_grant_test closed_project_check_interrupted_test ordinary_finance_transfer_test
ordinary_history_find_test personal_pins_test ordinary_sites_edit_test ordinary_code_snapshot_test
ordinary_spaces_listener_test closed_exec_queue_test ordinary_spaces_host_resume_test
closed_work_document_tools_test ordinary_spaces_startup_test
""".split())
ASSERTIONS = {
    "app_control": "Pending poll race / missing response",
    "measurement_editor_task6_tests": "Missing editor progress",
    "host_history_synthetic_tests": "History snapshot still present",
    "work": "Work refresh read count",
    "document_paper": "Document image height",
    "finance_parity": "CSV error parity",
    "closed_work_legacy_test": "Legacy save outcome",
    "windows_services": "File retention rejection",
    "closed_project_rebind_test": "Unsupported project rebind",
    "closed_project_text_edit_test": "Unsupported project text edit",
}


def classify(file, message, body):
    stem = file.removesuffix(".rs")
    if message.endswith(": Rejected"):
        return "Host launch rejected"
    if "kind: NotFound" in message and "code: 3," in message and stem in NODE_SPAWNS:
        return "Pinned Node spawn path missing"
    if "child failed: exit code: 101" in message:
        return "Nested host child failed"
    if message in {"service event deadline", "parent/worker failed to start"}:
        return "Host or service timeout"
    if "Cannot find module '" in body:
        return "Missing archived JS import"
    if "Cannot find package '" in body:
        return "Missing Node package"
    if file == "msp_interop.rs":
        return "SDK interop fixture exit"
    if message == "missing MUSEBENCH_LG_BASE":
        return "Missing MUSEBENCH_LG_BASE"
    if message.startswith("pinned Node"):
        return "Missing MUSEBENCH_LG_NODE"
    if message.startswith("verified retained source"):
        return "Missing MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT"
    if message.startswith("build the Windows Job helper"):
        return "Missing Windows Job helper"
    if file in TARGET_DIR and "Option::unwrap" in message:
        return "Missing CARGO_TARGET_DIR"
    if file == "closed_schedule_wake_test.rs" and 'right: "deps"' in body:
        return "Unexpected test binary directory"
    if stem in ORACLES:
        return "Original fixture exit or missing output"
    if file == "artifact.rs" and 'right: "identity"' in body:
        return "Artifact validation stage"
    if file == "work_domain_parity.rs":
        if "compat-render-document" in message:
            return "Document HTML parity"
        if "motion-review-array-like-charts" in message:
            return "Motion chart validation parity"
    return ASSERTIONS.get(stem, "Unclassified")


def summarize(log):
    groups = defaultdict(Counter)
    offset = 0
    targets = 0
    for result in RESULT.finditer(log):
        count = result.group(1)
        blocks = BLOCK.findall(log[offset:result.start()])
        if len(blocks) != int(count):
            raise ValueError(f"Target {targets + 1} has incomplete or unsupported output")
        targets += 1
        for test, body in blocks:
            panic = PANIC.search(body)
            if not panic:
                raise ValueError("Missing panic location in test output")
            path, _, message = panic.groups()
            file = path.replace("\\", "/").split("/")[-1]
            groups[classify(file, message, body)][file, test] += 1
        offset = result.end()
    footer = re.search(r"^error: (\d+) targets? failed:", log, re.M)
    if not targets or not footer or int(footer.group(1)) != targets:
        raise ValueError("Expected a complete Cargo log with rerun hints")
    nested = sum(map(int, re.findall(r"^test result: FAILED\. \d+ passed; (\d+)", log, re.M)))
    all_tests = sum(groups.values(), Counter())
    failures = sum(all_tests.values())
    print(f"{targets} targets, {failures} failures, {len(all_tests)} distinct tests, "
          f"{failures - len(all_tests)} repeats, {nested - failures} nested failures excluded")
    print("| Failure signature | Failures | Distinct | Repeats |")
    print("| --- | ---: | ---: | ---: |")
    for label, tests in sorted(groups.items(), key=lambda row: (-sum(row[1].values()), row[0])):
        total = sum(tests.values())
        print(f"| {label} | {total} | {len(tests)} | {total - len(tests)} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    args = parser.parse_args()
    summarize(args.log.read_text(encoding="utf-8", errors="replace"))
