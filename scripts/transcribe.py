#!/usr/bin/env python3
"""Transcribe a media file to SRT captions with faster-whisper.

Usage: transcribe.py INPUT_MEDIA OUTPUT.srt [model] [words|chunks]

Designed to be called by rustcut-studio for the auto-captions feature:
audio is extracted by the caller, segments become caption clips. The
model defaults to `tiny` for CPU interactivity; base/small give better
accuracy at 4-10x the time. Models download once to the HF cache.
"""
import os
import sys



def format_srt_time(time: float) -> str:
    millis = round(max(0.0, time) * 1000.0)
    hours, millis = divmod(millis, 3_600_000)
    minutes, millis = divmod(millis, 60_000)
    seconds, millis = divmod(millis, 1000)
    return f"{hours:02}:{minutes:02}:{seconds:02},{millis:03}"


def main() -> int:
    usage = "usage: transcribe.py INPUT OUTPUT.srt [model] [words|chunks]"
    if len(sys.argv) > 1 and sys.argv[1] in {"-h", "--help"}:
        print(usage)
        return 0
    if len(sys.argv) < 3 or len(sys.argv) > 5:
        print(usage, file=sys.stderr)
        return 2
    if len(sys.argv) > 4 and sys.argv[4] not in {"words", "chunks"}:
        print(f"unknown transcription mode: {sys.argv[4]}", file=sys.stderr)
        print(usage, file=sys.stderr)
        return 2
    media, output = sys.argv[1], sys.argv[2]
    if not os.path.isfile(media):
        print(f"input media not found: {media}", file=sys.stderr)
        return 2
    model_name = sys.argv[3] if len(sys.argv) > 3 else "tiny"
    word_mode = len(sys.argv) > 4 and sys.argv[4] == "words"
    from faster_whisper import WhisperModel

    model = WhisperModel(model_name, device="cpu", compute_type="int8")
    segments, _info = model.transcribe(media, vad_filter=True, word_timestamps=True)
    # word-level chunking, CapCut-style: short fast captions of a few words
    # each, split on pauses and punctuation instead of long sentence blocks
    words = []
    for segment in segments:
        for word in segment.words or []:
            text = word.word.strip()
            if text and word.end > word.start:
                words.append((word.start, word.end, text))
    blocks = []
    chunk = []
    for start, end, text in words:
        # word mode: every word its own caption — the tiktok karaoke style
        # where captions pop word by word exactly as spoken
        if chunk and (word_mode or start - chunk[-1][1] > 0.6 or len(chunk) >= 4):
            blocks.append(chunk)
            chunk = []
        chunk.append((start, end, text))
        if not word_mode and text.endswith((".", "!", "?", ",", ";", ":")) and len(chunk) >= 2:
            blocks.append(chunk)
            chunk = []
    if chunk:
        blocks.append(chunk)
    blocks = [
        (group[0][0], group[-1][1], " ".join(word for _, _, word in group))
        for group in blocks
    ]
    if not blocks:
        print("no speech detected", file=sys.stderr)
        return 1
    with open(output, "w") as fh:
        for index, (start, end, text) in enumerate(blocks, 1):
            fh.write(
                f"{index}\n{format_srt_time(start)} --> {format_srt_time(end)}\n{text}\n\n"
            )
    print(f"transcribed {len(blocks)} segments")
    return 0


if __name__ == "__main__":
    sys.exit(main())
