"""Tests for the pure target-classification decision in vision.py (no camera needed).

Run:  python3 -m unittest   (from this folder)
vision.py quits at import when OpenCV is missing, so these tests skip then.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

try:
    import numpy  # noqa: F401
    import cv2  # noqa: F401
    import vision
except (ImportError, SystemExit):
    vision = None


@unittest.skipIf(vision is None, "numpy / OpenCV not installed")
class ClassifyDecision(unittest.TestCase):
    def test_detector_picks_person_dog_cat(self):
        self.assertEqual(vision.classify_decision([("person", 0.9)], None, 50.0), ("person", 0.9))
        self.assertEqual(vision.classify_decision([("dog", 0.6)], None, 50.0), ("dog", 0.6))
        self.assertEqual(vision.classify_decision([("cat", 0.46)], None, 50.0), ("cat", 0.46))

    def test_below_the_score_threshold_does_not_count(self):
        self.assertEqual(vision.classify_decision([("person", 0.44)], None, 50.0)[0], "other")
        self.assertEqual(vision.classify_decision([("dog", 0.449)], None, 50.0)[0], "other")
        self.assertEqual(vision.classify_decision([("dog", 0.45)], None, 50.0)[0], "dog")

    def test_a_person_wins_over_a_pet(self):
        self.assertEqual(vision.classify_decision([("dog", 0.95), ("person", 0.5)], None, 50.0)[0], "person")

    def test_other_objects(self):
        self.assertEqual(vision.classify_decision([("other", 0.8)], None, 50.0), ("other", 0.8))
        self.assertEqual(vision.classify_decision([], None, 50.0)[0], "other")

    def test_dark_room_with_nothing_seen(self):
        self.assertEqual(vision.classify_decision([], None, 3.0)[0], "unknown_dark")
        self.assertEqual(vision.classify_decision([], None, 8.0)[0], "other")
        # Something clearly seen is still reported in the dark.
        self.assertEqual(vision.classify_decision([("person", 0.8)], None, 1.0)[0], "person")

    def test_fallback_without_a_detector_model(self):
        self.assertEqual(vision.classify_decision(None, True, 50.0)[0], "person")
        self.assertEqual(vision.classify_decision(None, True, 2.0)[0], "person")
        self.assertEqual(vision.classify_decision(None, False, 50.0)[0], "other")
        self.assertEqual(vision.classify_decision(None, False, 7.9)[0], "unknown_dark")
        self.assertEqual(vision.classify_decision(None, None, 7.9)[0], "unknown_dark")
        self.assertEqual(vision.classify_decision(None, None, 40.0)[0], "other")

    def test_coco_labels(self):
        self.assertEqual(vision.ObjectDetector._label(0), "person")
        self.assertEqual(vision.ObjectDetector._label(16), "dog")
        self.assertEqual(vision.ObjectDetector._label(15), "cat")
        self.assertEqual(vision.ObjectDetector._label(56), "other")


@unittest.skipIf(vision is None, "numpy / OpenCV not installed")
class QrScanPick(unittest.TestCase):
    def test_pick_code_takes_the_first_usable_result(self):
        self.assertIsNone(vision.pick_code([]))
        self.assertIsNone(vision.pick_code([("", "QR_CODE"), ("   ", "EAN13"), (None, "x")]))
        self.assertEqual(vision.pick_code([("", "QR_CODE"), (b"4006381333931", "EAN13")]), ("4006381333931", "EAN13"))
        self.assertEqual(vision.pick_code([("a\x00b", None)]), ("ab", "QR_CODE"))
        self.assertEqual(len(vision.pick_code([("x" * 5000, "QR_CODE")])[0]), 2000)


if __name__ == "__main__":
    unittest.main()
