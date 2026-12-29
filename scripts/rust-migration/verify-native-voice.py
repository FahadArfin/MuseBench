"""Opt-in paid composer test with two synthetic, mono PCM16 24 kHz WAVs.

Use only test speech. The first clip should ask to make a button blue and
keep its label easy to read. The second should ask for two plus two as a
number. The key file is the same one offered by the inline Downloads action.
No user profile is opened. No key or microphone audio goes into the log.
"""

import argparse
import json
import os
from pathlib import Path
import uuid
import wave

from native_private_window import capture, prepare


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("test_host", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("dictation", type=Path)
    parser.add_argument("question", type=Path)
    parser.add_argument("--preconfigured", action="store_true",
                        help="Seed the disposable credential, then click both composer controls")
    parser.add_argument("--use-meta-credits", action="store_true", required=True,
                        help="Send both WAVs to Meta using separate paid API credits")
    args = parser.parse_args()
    key = Path(os.environ["USERPROFILE"]) / "Downloads" / "meta api key.txt"
    if not key.is_file() or key.is_symlink():
        parser.error("Missing the Downloads key file")
    for clip in [args.dictation, args.question]:
        if not clip.is_file() or clip.is_symlink() or clip.stat().st_size > 500_000:
            parser.error("Use two short test WAVs")
        with wave.open(str(clip), "rb") as audio:
            if (audio.getnchannels(), audio.getframerate(), audio.getsampwidth()) != (1, 24000, 2):
                parser.error("Expected mono PCM16 24 kHz")
            if not 0 < audio.getnframes() <= 240000:
                parser.error("Use at most 10 seconds of synthetic speech")
    exe, run, target = prepare(parser, args.test_host, args.sha256, "voice")
    tag = "MuseBenchProbe" + uuid.uuid4().hex
    os.environ.update(MUSEBENCH_PROBE_DESKTOP=tag, CARGO_TARGET_DIR=str(target),
                      RUST_MIN_STACK="67108864", MB_TEST_FEATURES="live-composer",
                      MB_TEST_KEY_FILE=str(key), MB_TEST_WAV=str(args.dictation.resolve()),
                      MB_TEST_CALL_WAV=str(args.question.resolve()),
                      MB_TEST_PRECONFIGURED="1" if args.preconfigured else "0")
    capture(exe, run, tag, "private_muse_voice_composer")
    proof = json.loads((run / "voice-verified.json").read_text("utf-8"))
    if (proof["oneClick"] != args.preconfigured
            or proof["previews"] < 2 or not proof["singleUnsentDraft"]
            or not proof["spokenAnswer"] or not proof["keyRemoved"]
            or not proof["replyCaption"] or not proof["finishMic"] or not proof["stopMic"]):
        raise RuntimeError("Incomplete voice checks")
    for name in ["voice-listening", "voice-draft", "voice-call", "voice-reply"]:
        if (run / f"{name}.jpg").stat().st_size < 10_000:
            raise RuntimeError("Missing desktop evidence")
    print(f'Live voice verified with {proof["previews"]} draft updates and a spoken answer.')


if __name__ == "__main__":
    main()
