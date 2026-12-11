#!/usr/bin/env python3
"""Offline speech-to-text for Dexa HomePod (Vosk small model).

    offline_stt.py --model <vosk model dir> <16 kHz mono 16-bit wav>

Prints one JSON line: {"text": "..."}.
Exit 2 = Vosk is not installed or the model cannot be loaded (the caller then just chimes).
"""

import argparse
import json
import sys
import wave


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("wav")
    args = ap.parse_args()

    try:
        from vosk import KaldiRecognizer, Model, SetLogLevel
    except ImportError:
        return 2

    try:
        SetLogLevel(-1)
        model = Model(args.model)
    except Exception:
        return 2

    with wave.open(args.wav, "rb") as wf:
        if wf.getnchannels() != 1 or wf.getsampwidth() != 2:
            return 1
        rec = KaldiRecognizer(model, wf.getframerate())
        while True:
            data = wf.readframes(4000)
            if not data:
                break
            rec.AcceptWaveform(data)
        result = json.loads(rec.FinalResult())

    sys.stdout.write(json.dumps({"text": result.get("text", "")}) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
