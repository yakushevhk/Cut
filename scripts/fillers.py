#!/usr/bin/env python3
"""Detect filler-word intervals in a media file with faster-whisper.

Usage: fillers.py INPUT_MEDIA [START END]

Prints one line per filler occurrence: "START END WORD" in source-media
seconds. rustcut-studio cuts these ranges like silence — the talking-head
cleanup workflow (ums, uhs, erms in English; эм/эээ/мм in Russian).
"""
import sys

from faster_whisper import WhisperModel

FILLERS = {
    "um", "uh", "umm", "uhm", "erm", "er", "hmm", "mm", "mmm", "hm",
    "эм", "эмм", "э", "ээ", "эээ", "мм", "ммм", "хм",
}


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: fillers.py INPUT [START END]", file=sys.stderr)
        return 2
    media = sys.argv[1]
    start = float(sys.argv[2]) if len(sys.argv) > 2 else 0.0
    end = float(sys.argv[3]) if len(sys.argv) > 3 else None
    import os
    # tiny is the interactive default; WHISPER_MODEL=small/base trades time
    # for noticeably better filler recognition on real speech
    model = WhisperModel(
        os.environ.get("WHISPER_MODEL", "tiny"), device="cpu", compute_type="int8"
    )
    kwargs = {}
    if end:
        kwargs["clip_timestamps"] = [start, end]
    segments, _info = model.transcribe(
        media, vad_filter=True, word_timestamps=True, **kwargs
    )
    for segment in segments:
        for word in segment.words or []:
            text = word.word.strip().lower().strip(".,!?")
            if text in FILLERS and word.end - word.start > 0.05:
                print(f"{word.start:.3f} {word.end:.3f} {text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
