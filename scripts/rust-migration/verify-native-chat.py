"""Verify one native Enter, paced output, switching and persisted chat history.

Use a SHA-256-pinned standalone debug test host with a fresh profile on a
private Windows desktop. All sends target a single-use inert CLI. The opt-in
signed-out case runs installed CLI probes with prompt admission disabled.
"""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import uuid

from native_private_window import capture, prepare


def verify_store(path, proof, mode):
    db = sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)
    try:
        task, prompt, project = proof["task"], proof.get("prompt"), proof["project"]
        rows = db.execute("SELECT id,json FROM execution_receipts WHERE task_id=?", (task,)).fetchall()
        if db.execute("SELECT 1 FROM execution_receipts WHERE task_id=?", (proof["other"],)).fetchone():
            raise RuntimeError("An unrelated chat was sent a prompt")
        draft = db.execute("SELECT json FROM code_drafts WHERE draft_key=?", (f"{project}:{task}",)).fetchone()
        if mode in ("signed-out", "overlap"):
            if rows or not draft or "Review this local note Ω." not in json.dumps(
                    json.loads(draft[0]), ensure_ascii=False):
                raise RuntimeError("Sign-in check must retain the draft without creating a receipt")
            return
        if mode in ("auth", "cancel", "escape"):
            if len(rows) != 1:
                raise RuntimeError("The failed/interrupted turn must have one receipt")
            result = json.loads(rows[0][1])
            if result["phase"] != "settled" or result["cleanup"] != "confirmed":
                raise RuntimeError("The failed/interrupted turn was left unsettled")
            if mode == "auth":
                if (result["acceptance"] != "unknown" or result["result"] != "unknown"
                        or not draft or "Review this local note Ω." not in json.dumps(
                            json.loads(draft[0]), ensure_ascii=False)):
                    raise RuntimeError("Unconfirmed sign-in failure should retain the draft")
            elif result["acceptance"] != "accepted" or result["result"] != "cancelled" or draft:
                raise RuntimeError("Stop failed to settle an accepted turn")
            return
        if mode == "legacy":
            rejected = [json.loads(row[1]) for row in rows if row[0] != prompt]
            if (len(rejected) != 1 or rejected[0]["acceptance"] != "rejected"
                    or rejected[0]["result"] != "rejected" or rejected[0]["cleanup"] != "confirmed"):
                raise RuntimeError("Missing model must fail before sending")
            rows = [row for row in rows if row[0] == prompt]
        if len(rows) != 1 or rows[0][0] != prompt:
            raise RuntimeError("Expected exactly one receipt for the submitted prompt")
        receipt = json.loads(rows[0][1])
        if [receipt[k] for k in ("phase", "acceptance", "result", "cleanup")] != [
                "settled", "accepted", "completed", "confirmed"]:
            raise RuntimeError("Chat did not complete and clean up")
        if draft:
            raise RuntimeError("The submitted draft was left behind")
        chat = json.loads(db.execute("SELECT json FROM tasks WHERE id=?", (task,)).fetchone()[0])
        sent = [(m["id"], m["text"]) for m in chat["messages"] if m["role"] == "user"]
        answers = [(m["turnId"], m["text"]) for m in chat["messages"] if m["role"] == "assistant"]
        if (chat["projectId"] != project or sent != [(prompt, "Review this local note Ω.")]
                or answers != [(prompt, "Pinned inert answer Ω.")]):
            raise RuntimeError("Stored chat did not match the submitted prompt and visible reply")
    finally:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("test_host", type=Path)
    parser.add_argument("sha256")
    start = parser.add_mutually_exclusive_group()
    for name, hint in {
        "project": "Empty project",
        "welcome": "New chat in the selected project",
        "quick": "New chat with no project chosen",
        "mixed": "A real Git diff followed by a new project chat",
        "disconnected": "Saved draft with no CLI selected",
        "legacy": "Unavailable saved model, change to default, then explicitly send",
        "auth": "CLI reports missing sign-in",
        "signed-out": "Check sign-in on the installed CLI, with admission disabled",
        "overlap": "Verify the installed CLI rejects a profile inside the repository",
        "cancel": "Click Stop after the first response update",
        "background": "Switch away and back during a first response",
        "finish-away": "Complete the active reply while a different chat is visible",
        "reload": "Recover a failed history read without resending the draft",
        "keyboard": "Ctrl+Tab while a connected response is streaming",
        "escape": "Press Escape after the first response update",
        "history-benchmark": "Measure native scrolling and process memory with synthetic history",
    }.items():
        start.add_argument("--" + name, dest="mode", action="store_const", const=name, help=hint)
    parser.set_defaults(mode="saved")
    args = parser.parse_args()
    mode = "enter-" + args.mode
    # The installed CLI rejects tool output in the enclosing Git checkout.
    # Keep the profile and its managed projects together outside this repository.
    parent = None
    if args.mode == "signed-out":
        parent = Path(os.environ.get("MUSEBENCH_DISPOSABLE_PARENT", Path.home()))
    exe, run, target = prepare(parser, args.test_host, args.sha256, mode, proof_parent=parent)
    if args.mode == "mixed":
        import runpy
        runpy.run_path(str(Path(__file__).with_name("verify-native-diff.py")))["stage_sources"](run)
        os.environ["MUSEBENCH_VISUAL_DIFF"] = "mixed"
    tag = "MuseBenchProbe" + uuid.uuid4().hex
    os.environ.update(MUSEBENCH_PROBE_DESKTOP=tag, CARGO_TARGET_DIR=str(target),
                      MB_TEST_FEATURES=mode, RUST_MIN_STACK="67108864")
    capture(exe, run, tag, "private_chat_enter_window")
    proof = json.loads((run / "observed.json").read_text("utf-8"))
    if args.mode == "history-benchmark":
        if proof["retained_rows"] != 600 or proof["scroll"]["samples"] != 120:
            raise RuntimeError("Incomplete history benchmark")
        print(json.dumps(proof, indent=2))
        return
    if proof["hub"] != (args.mode in ("project", "mixed")):
        raise RuntimeError("Unexpected entry point")
    verify_store(run.parent / "disposable-profile" / "source-data" / "musebench.sqlite", proof, args.mode)
    stages = {
        "auth": ["draft", "auth"],
        "signed-out": ["draft", "auth", "account", "options", "key", "resumed"],
        "overlap": ["draft", "auth"],
        "cancel": ["draft", "partial", "stopped"],
        "escape": ["draft", "partial", "stopped"],
    }.get(args.mode, ["draft", "partial", "live", "final", "returned"])
    if args.mode == "disconnected":
        stages.extend(["dictate", "restricted", "full"])
    if args.mode == "legacy":
        stages.extend(["model", "retry"])
    if args.mode == "reload":
        stages.append("reload")
    if args.mode == "finish-away":
        stages.append("away")
    if args.mode in ("background", "keyboard"):
        stages.extend(["away", "resumed"])
    for stage in stages:
        if (run / f"chat-{stage}.jpg").stat().st_size < 10000:
            raise RuntimeError(f"Missing chat capture for {stage}")
    count = "no dispatch" if args.mode in ("signed-out", "overlap") else "one dispatch"
    print(f"{mode} verified {count}, the saved state and " + ", ".join(stages) + ".")


if __name__ == "__main__":
    main()
