"""Unit tests for the Dexa Homepot wake-word listener sidecar."""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
from pathlib import Path

import numpy as np

LISTENER_DIR = Path(__file__).resolve().parent
if str(LISTENER_DIR) not in sys.path:
    sys.path.insert(0, str(LISTENER_DIR))

from listener import CHUNK_BYTES, DEFAULT_MODEL, WakeListener  # noqa: E402
from scoring import Trigger  # noqa: E402
from tflite_numpy import Interpreter  # noqa: E402


def _has_pymicro_features() -> bool:
    try:
        import pymicro_features  # noqa: F401
        return True
    except ImportError:
        return False


class TestScoringTrigger(unittest.TestCase):
    def test_trigger_threshold_streak_and_cooldown(self) -> None:
        trig = Trigger({"dexa": 0.8}, engine="microwakeword", trigger_level=2, cooldown_s=2.0)
        self.assertIsNone(trig.step({"dexa": 0.85}, 0.1))
        det = trig.step({"dexa": 0.90}, 0.2)
        self.assertIsNotNone(det)
        assert det is not None
        self.assertEqual(det.word, "dexa")
        self.assertAlmostEqual(det.score, 0.90)

        # Within cooldown -> suppressed even with consecutive high scores
        self.assertIsNone(trig.step({"dexa": 0.95}, 1.0))
        self.assertIsNone(trig.step({"dexa": 0.95}, 1.5))

        # After cooldown, a sub-threshold frame resets the streak, then trigger_level=2 steps fires
        self.assertIsNone(trig.step({"dexa": 0.10}, 2.1))
        self.assertIsNone(trig.step({"dexa": 0.91}, 2.2))
        det2 = trig.step({"dexa": 0.92}, 2.3)
        self.assertIsNotNone(det2)


class TestTfliteNumpy(unittest.TestCase):
    @unittest.skipUnless(DEFAULT_MODEL.is_file(), f"wake model missing at {DEFAULT_MODEL}")
    def test_interpreter_shape_and_inference(self) -> None:
        interp = Interpreter(model_path=str(DEFAULT_MODEL))
        interp.allocate_tensors()
        in_details = interp.get_input_details()
        out_details = interp.get_output_details()

        self.assertEqual(len(in_details), 1)
        self.assertEqual(len(out_details), 1)
        in_shape = tuple(int(x) for x in in_details[0]["shape"])
        self.assertEqual(len(in_shape), 3)
        self.assertEqual(in_shape[0], 1)
        self.assertEqual(in_shape[2], 40)

        zeros = np.zeros(in_shape, dtype=in_details[0]["dtype"])
        interp.set_tensor(in_details[0]["index"], zeros)
        interp.invoke()
        out = interp.get_tensor(out_details[0]["index"])
        self.assertEqual(out.size, 1)


class TestWakeListenerIntegration(unittest.TestCase):
    @unittest.skipUnless(
        _has_pymicro_features() and DEFAULT_MODEL.is_file(),
        "requires pymicro_features and ~/.local/share/dexa/models/wake/dexa.tflite",
    )
    def test_silence_produces_zero_wakes(self) -> None:
        listener = WakeListener(model_path=DEFAULT_MODEL)
        self.assertEqual(listener.word, "dexa")
        self.assertGreater(listener.threshold, 0.5)
        silence_chunk = b"\x00" * CHUNK_BYTES
        detections = []
        for _ in range(200):  # 200 * 10 ms = 2.0 s
            det = listener.feed_chunk(silence_chunk)
            if det is not None:
                detections.append(det)
        self.assertEqual(detections, [])

    @unittest.skipUnless(
        _has_pymicro_features() and DEFAULT_MODEL.is_file(),
        "requires pymicro_features and ~/.local/share/dexa/models/wake/dexa.tflite",
    )
    def test_cli_json_protocol_and_clean_eof(self) -> None:
        silence = b"\x00" * (CHUNK_BYTES * 50)  # 0.5 s of silence
        proc = subprocess.run(
            [sys.executable, str(LISTENER_DIR / "listener.py"), "--model", str(DEFAULT_MODEL)],
            input=silence,
            capture_output=True,
            timeout=15,
            check=False,
        )
        stderr_text = proc.stderr.decode("utf-8", "replace")
        self.assertEqual(proc.returncode, 0, msg=stderr_text)
        self.assertNotIn("Traceback", stderr_text)
        lines = [ln for ln in proc.stdout.decode("utf-8").splitlines() if ln.strip()]
        self.assertGreaterEqual(len(lines), 1)
        ready = json.loads(lines[0])
        self.assertEqual(ready["event"], "ready")
        self.assertEqual(ready["word"], "dexa")
        self.assertAlmostEqual(ready["threshold"], 0.955, places=3)
        self.assertEqual(len(lines), 1)


if __name__ == "__main__":
    unittest.main()
