#!/usr/bin/env python3
"""Wake-word listener sidecar for Dexa HomePod.

Reads 16 kHz mono signed 16-bit PCM from stdin in 10 ms chunks (320 bytes = 160 samples),
extracts 40 micro-speech features via `pymicro_features.MicroFrontend`, runs a streaming
TFLite model (`ai_edge_litert` -> `tflite_runtime` -> `tflite_numpy`), and emits JSON
lines to stdout.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import deque
from pathlib import Path
from typing import Any

import numpy as np

# Ensure sibling modules (`scoring.py`, `tflite_numpy.py`) are importable when run as a script.
_HERE = str(Path(__file__).resolve().parent)
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)

from scoring import Detection, Trigger  # noqa: E402

SAMPLE_RATE = 16000
CHUNK_SAMPLES = 160
CHUNK_BYTES = CHUNK_SAMPLES * 2  # 320 bytes per 10 ms mono int16 frame
FEATURES = 40
SLIDING_WINDOW = 5
WARMUP_OUTPUTS = 6
DEFAULT_THRESHOLD = 0.9
DEFAULT_MODEL = Path.home() / ".local/share/dexa/models/wake/dexa.tflite"


def _interpreter_class() -> Any:
    """Return the first available TFLite Interpreter class."""
    try:
        from ai_edge_litert.interpreter import Interpreter
        return Interpreter
    except ImportError:
        pass
    try:
        from tflite_runtime.interpreter import Interpreter  # type: ignore[no-redef]
        return Interpreter
    except ImportError:
        pass
    from tflite_numpy import Interpreter  # type: ignore[no-redef]
    return Interpreter


def load_manifest(model_path: Path) -> dict[str, Any]:
    """Load `<model_path>.json` manifest if present, else empty dict."""
    manifest_path = Path(f"{model_path}.json")
    if not manifest_path.is_file():
        return {}
    try:
        data = json.loads(manifest_path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def resolve_threshold(configured: float | None, manifest: dict[str, Any]) -> float:
    """Resolve effective threshold: CLI override > manifest `recommended_threshold` > DEFAULT_THRESHOLD."""
    if configured is not None and configured > 0:
        return float(configured)
    rec = manifest.get("recommended_threshold")
    try:
        val = float(rec)  # type: ignore[arg-type]
    except (TypeError, ValueError):
        return DEFAULT_THRESHOLD
    return val if 0.0 < val < 1.0 else DEFAULT_THRESHOLD


class StreamingModel:
    """One microWakeWord streaming TFLite model: push 40-feature slices, get a score every `stride` slices."""

    def __init__(self, path: Path, interpreter_cls: Any = None) -> None:
        self.path = Path(path)
        self._interp_cls = interpreter_cls or _interpreter_class()
        self._interp = self._interp_cls(model_path=str(self.path))
        self._interp.allocate_tensors()
        self._in = self._interp.get_input_details()[0]
        self._out = self._interp.get_output_details()[0]
        shape = tuple(int(x) for x in self._in["shape"])
        if len(shape) != 3 or shape[2] != FEATURES:
            raise ValueError(f"{self.path.name}: input shape {shape} is not [1, stride, {FEATURES}]")
        self.stride = shape[1]
        self._quantized = self._in["dtype"] == np.int8
        in_q = self._in.get("quantization_parameters") or {}
        self._in_scale = float(in_q["scales"][0]) if len(in_q.get("scales", ())) else 1.0
        self._in_zero = int(in_q["zero_points"][0]) if len(in_q.get("zero_points", ())) else 0
        out_q = self._out.get("quantization_parameters") or {}
        self._out_scale = float(out_q["scales"][0]) if len(out_q.get("scales", ())) else 1.0
        self._out_zero = int(out_q["zero_points"][0]) if len(out_q.get("zero_points", ())) else 0
        if self._out["dtype"] == np.uint8 and not len(out_q.get("scales", ())):
            self._out_scale = 1.0 / 255.0
        self._slices: list[np.ndarray] = []
        self._prime()

    def _prime(self) -> None:
        zeros = np.zeros(self._in["shape"], dtype=self._in["dtype"])
        self._interp.set_tensor(self._in["index"], zeros)

    def push(self, features: np.ndarray) -> float | None:
        """Push one 40-feature slice; returns probability every `stride` slices, else None."""
        self._slices.append(np.asarray(features, dtype=np.float32))
        if len(self._slices) < self.stride:
            return None
        chunk = np.stack(self._slices[: self.stride])
        self._slices = self._slices[self.stride :]
        if self._quantized:
            q = np.round(chunk / self._in_scale + self._in_zero)
            data = np.clip(q, -128, 127).astype(np.int8)
        else:
            data = chunk.astype(self._in["dtype"])
        self._interp.set_tensor(self._in["index"], data.reshape(self._in["shape"]))
        self._interp.invoke()
        raw = self._interp.get_tensor(self._out["index"]).reshape(-1)[0]
        if self._out["dtype"] in (np.uint8, np.int8):
            return float(self._out_scale * (float(raw) - self._out_zero))
        return float(raw)

    def reset(self) -> None:
        self._slices = []
        self._interp = self._interp_cls(model_path=str(self.path))
        self._interp.allocate_tensors()
        self._prime()


class WakeListener:
    """Streaming microWakeWord listener operating on 10 ms (320-byte) 16 kHz mono s16le chunks."""

    def __init__(
        self,
        model_path: Path | str = DEFAULT_MODEL,
        word: str | None = None,
        threshold: float | None = None,
        cooldown_s: float = 2.0,
        trigger_level: int | None = None,
        window: int = SLIDING_WINDOW,
        warmup: int = WARMUP_OUTPUTS,
        reset_on_wake: bool = False,
        frontend: Any = None,
        stream: StreamingModel | None = None,
    ) -> None:
        self.model_path = Path(model_path).expanduser()
        manifest = load_manifest(self.model_path)
        self.word = word or str(manifest.get("word") or self.model_path.stem.split(".")[0])
        self.threshold = resolve_threshold(threshold, manifest)
        level = trigger_level if trigger_level is not None else int(manifest.get("trigger_level", 1))
        self.cooldown_s = float(cooldown_s)
        self.reset_on_wake = bool(reset_on_wake)

        if frontend is None:
            from pymicro_features import MicroFrontend
            self._frontend = MicroFrontend()
        else:
            self._frontend = frontend

        self._stream = stream if stream is not None else StreamingModel(self.model_path)
        self._window = max(1, int(window))
        self._recent: deque[float] = deque(maxlen=self._window)
        self._warmup = max(0, int(warmup))
        self._warm = self._warmup
        self._fed_samples = 0
        self.trigger = Trigger(
            thresholds={self.word: self.threshold},
            engine="microwakeword",
            trigger_level=level,
            cooldown_s=self.cooldown_s,
        )

    def feed_chunk(self, pcm_bytes: bytes) -> Detection | None:
        """Feed one 10 ms chunk (320 bytes of s16le PCM). Returns Detection or None."""
        if len(pcm_bytes) != CHUNK_BYTES:
            raise ValueError(f"expected {CHUNK_BYTES} bytes (10 ms), got {len(pcm_bytes)}")
        self._fed_samples += CHUNK_SAMPLES
        result = self._frontend.process_samples(pcm_bytes)
        feats = getattr(result, "features", None)
        if not feats:
            return None
        prob = self._stream.push(np.asarray(feats, dtype=np.float32))
        if prob is None:
            return None
        if self._warm > 0:
            self._warm -= 1
            return None
        self._recent.append(prob)
        score = sum(self._recent) / len(self._recent)
        det = self.trigger.step({self.word: score}, self._fed_samples / SAMPLE_RATE)
        if det is not None and self.reset_on_wake:
            self.reset_stream()
        return det

    def reset_stream(self) -> None:
        """Reset frontend and TFLite streaming state while preserving trigger cooldown."""
        self._recent.clear()
        self.trigger.reset()
        reset_fn = getattr(self._frontend, "reset", None)
        if callable(reset_fn):
            reset_fn()
        self._stream.reset()
        self._warm = self._warmup


def _emit(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Dexa HomePod wake-word listener sidecar")
    parser.add_argument(
        "--model",
        type=Path,
        default=DEFAULT_MODEL,
        help="Path to microWakeWord .tflite model (default: ~/.local/share/dexa/models/wake/dexa.tflite)",
    )
    parser.add_argument("--word", type=str, default=None, help="Override wake word name")
    parser.add_argument("--threshold", type=float, default=None, help="Override wake detection threshold")
    parser.add_argument("--cooldown", type=float, default=2.0, help="Cooldown in seconds between wake events")
    parser.add_argument("--trigger-level", type=int, default=None, help="Consecutive steps above threshold")
    parser.add_argument("--reset-on-wake", action="store_true", help="Reset streaming state after each wake")
    args = parser.parse_args(argv)

    listener = WakeListener(
        model_path=args.model,
        word=args.word,
        threshold=args.threshold,
        cooldown_s=args.cooldown,
        trigger_level=args.trigger_level,
        reset_on_wake=args.reset_on_wake,
    )

    try:
        _emit({"event": "ready", "word": listener.word, "threshold": round(listener.threshold, 6)})
        stdin_buf = sys.stdin.buffer
        while True:
            chunk = stdin_buf.read(CHUNK_BYTES)
            if not chunk or len(chunk) < CHUNK_BYTES:
                break
            det = listener.feed_chunk(chunk)
            if det is not None:
                _emit({"event": "wake", "word": det.word, "score": round(det.score, 4)})
    except (BrokenPipeError, KeyboardInterrupt):
        return 0
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
