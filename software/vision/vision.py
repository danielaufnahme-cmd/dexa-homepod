#!/usr/bin/env python3
"""
Dexa HomePod Camera Sidecar (OpenCV + YuNet/SFace + MediaPipe Hands + QR).

- Dynamic FPS: runs at --idle-fps (default 10) at 160x120 when idle, bumps to --active-fps
  (default 30) at 320x240 when motion/person is detected, and snaps maximum-resolution frames on
  Peace Sign for Photo Preview / Claude Vision.
- Camera: Picamera2 (Pi 5 CSI, Sony IMX219) when available, else an OpenCV capture device.
- Emits newline-delimited JSON events on stdout for homepod's Rust VisionService:
    presence, presence_beat, ambient_lux, gesture, qr_code, face_detected, finger_count, stats, verify
- Takes small requests from Rust as flag files in --data-dir (a file counts while it is fresh):
    live.request     write live.jpg about 10x a second (smart mirror, MJPEG stream)
    hires.request    write one full-resolution hires.jpg (document scan, timelapse)
    fingers.request  for a few seconds count 1-5 raised fingers instead of other gestures
    facefast.request report faces 4x a second (anti-oversleep "awake" check)
    verify.request   radar says somebody is there: classify the target once and emit a `verify` event
    qrscan.request   one on-demand QR / bar code scan (works even while camera.sleep exists): the first code
                     found in the next ~20 s is written to qrscan.json as {"text": ..., "format": ...}
    camera.sleep     (a flag that exists, not a request) the radar sees nobody: skip all heavy work;
                     only a `verify.request` still wakes the loop for one frame

Everything optional degrades quietly: no OpenCV -> exit, no MediaPipe -> no hand gestures,
no YuNet/SFace models -> faces are found (Haar) but not recognized.

Target classification (`verify.request`, or `--classify-target IMAGE` for one picture, which prints one JSON
line): with `<models>/efficientdet_lite0.tflite` or `<models>/yolov8n.onnx` one frame is run through the
object detector (person / dog / cat / other, score >= 0.45). Without a model: a face, hands or a HOG
people detector means `person`; a dark room (brightness below 8) means `unknown_dark`; else `other`.
"""

import argparse
import json
import os
import sys
import time

try:
    import cv2
    import numpy as np
except ImportError:
    # Graceful idle when OpenCV is not installed on dev desktop
    # (exit 2 for --check-face: "cannot check", never "face found").
    sys.exit(2 if ("--check-face" in sys.argv or "--classify-target" in sys.argv) else 0)

try:
    import mediapipe as mp
    HAS_MEDIAPIPE = True
except ImportError:
    HAS_MEDIAPIPE = False

YUNET_FILE = "face_detection_yunet_2023mar.onnx"
SFACE_FILE = "face_recognition_sface_2021dec.onnx"
# SFace cosine similarity above this is "the same person" (OpenCV's recommended threshold).
SFACE_MATCH = 0.363


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def pick_code(candidates):
    """The first usable (text, format) of decoder results: non-empty text without NUL bytes, bounded.

    candidates: iterable of (text, format) from the QR decoder and the optional bar code decoder."""
    for text, fmt in candidates:
        if isinstance(text, bytes):
            text = text.decode("utf-8", "replace")
        if not isinstance(text, str):
            continue
        text = text.replace("\x00", "").strip()
        if text:
            return text[:2000], str(fmt or "QR_CODE")
    return None


def decode_codes(frame, qr_detector):
    """Look for a QR code (OpenCV) and, when pyzbar is installed, bar codes. Returns (text, format) or None."""
    found = []
    try:
        text, _pts, _ = qr_detector.detectAndDecode(frame)
        found.append((text, "QR_CODE"))
    except Exception:
        pass
    if not pick_code(found):
        try:
            from pyzbar import pyzbar  # optional
            found.extend((r.data, r.type) for r in pyzbar.decode(frame))
        except Exception:
            pass
    return pick_code(found)


def write_json_atomic(path, obj):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f)
    os.replace(tmp, path)


def flag_fresh(path, max_age_s):
    """True if the request file exists and was touched within `max_age_s` seconds."""
    try:
        return (time.time() - os.path.getmtime(path)) <= max_age_s
    except OSError:
        return False


def write_jpeg_atomic(path, frame, quality):
    """Write a JPEG so that a reader never sees half a file."""
    tmp = path + ".tmp.jpg"
    if cv2.imwrite(tmp, frame, [int(cv2.IMWRITE_JPEG_QUALITY), quality]):
        os.replace(tmp, path)


def extended_fingers(lm):
    """[thumb, index, middle, ring, pinky] -> True where the finger is raised."""
    tips = [8, 12, 16, 20]
    pips = [6, 10, 14, 18]
    # Thumb: compare x distance from index MCP
    ext = [abs(lm[4].x - lm[5].x) > 0.08]
    for tip, pip in zip(tips, pips):
        ext.append(lm[tip].y < lm[pip].y - 0.02)
    return ext


def count_fingers(lm):
    """Number of raised fingers, 0-5."""
    return sum(1 for e in extended_fingers(lm) if e)


def detect_palm_state(lm):
    """Return 'open', 'closed', 'peace', 'finger_gun', 'thumb_open', or None."""
    extended = extended_fingers(lm)
    count_4 = sum(extended[1:])
    if extended[1] and extended[2] and not extended[3] and not extended[4]:
        return "peace"
    if extended[0] and extended[1] and not extended[2] and not extended[3] and not extended[4]:
        return "finger_gun"
    if count_4 == 4 and extended[0]:
        return "open"
    if count_4 == 0 and not extended[0]:
        return "closed"
    if count_4 == 0 and extended[0]:
        return "thumb_open"
    return None


def is_ok_sign(lm):
    """Thumb tip touching index tip, the other three fingers raised."""
    ext = extended_fingers(lm)
    pinch = ((lm[4].x - lm[8].x) ** 2 + (lm[4].y - lm[8].y) ** 2) ** 0.5
    palm = ((lm[0].x - lm[9].x) ** 2 + (lm[0].y - lm[9].y) ** 2) ** 0.5
    return pinch < 0.35 * max(palm, 1e-6) and ext[2] and ext[3] and ext[4]


def is_three_fingers(lm):
    """Index, middle and ring raised; thumb and pinky folded."""
    ext = extended_fingers(lm)
    return ext[1] and ext[2] and ext[3] and not ext[4] and not ext[0]


class HoldGesture:
    """A pose fires once after being held `hold_s` without a break, then rests for `cooldown_s`.

    Normal hand movement while talking shows the pose for a moment at most, so it never fires.
    """

    def __init__(self, hold_s=1.2, cooldown_s=3.0):
        self.hold_s = hold_s
        self.cooldown_s = cooldown_s
        self.since = None
        self.rest_until = 0.0

    def update(self, shown, now):
        if now < self.rest_until or not shown:
            self.since = None
            return False
        if self.since is None:
            self.since = now
            return False
        if now - self.since >= self.hold_s:
            self.since = None
            self.rest_until = now + self.cooldown_s
            return True
        return False


class SteadyCount:
    """A finger count only counts once it has been held without change for `hold_s`."""

    def __init__(self, hold_s=1.0):
        self.hold_s = hold_s
        self.value = None
        self.since = 0.0

    def update(self, value, now):
        """Feed the current count; returns it once it has been steady long enough, else None."""
        if value != self.value:
            self.value = value
            self.since = now
            return None
        if value is not None and 1 <= value <= 5 and now - self.since >= self.hold_s:
            self.value = None
            return value
        return None


def check_face(path):
    """Exit 0 if the image shows a face, 1 if it does not, 2 if it cannot be checked."""
    try:
        img = cv2.imread(path)
        if img is None:
            return 1
        cascade = cv2.CascadeClassifier(
            os.path.join(cv2.data.haarcascades, "haarcascade_frontalface_default.xml")
        )
        if cascade.empty():
            return 2
        gray = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
        side = max(gray.shape)
        if side > 640:
            scale = 640.0 / side
            gray = cv2.resize(gray, None, fx=scale, fy=scale)
        faces = cascade.detectMultiScale(gray, scaleFactor=1.1, minNeighbors=5, minSize=(40, 40))
        return 0 if len(faces) > 0 else 1
    except Exception:
        return 2


class Camera:
    """Picamera2 on the Pi 5 (CSI camera), else any OpenCV capture device."""

    def __init__(self, index):
        self.picam = None
        self.cap = None
        try:
            from picamera2 import Picamera2
            cam = Picamera2()
            cam.configure(cam.create_video_configuration(main={"size": (1640, 1232), "format": "RGB888"}))
            cam.start()
            self.picam = cam
            return
        except Exception:
            self.picam = None
        cap = cv2.VideoCapture(index)
        if cap.isOpened():
            self.cap = cap

    def ok(self):
        return self.picam is not None or self.cap is not None

    def read(self):
        """One BGR frame or None."""
        try:
            if self.picam is not None:
                # Picamera2 "RGB888" is already in OpenCV's BGR byte order.
                return self.picam.capture_array()
            ok, frame = self.cap.read()
            return frame if ok else None
        except Exception:
            return None


class FaceEngine:
    """Finds faces, tells whether eyes are open, and recognizes enrolled users when it can."""

    def __init__(self, models_dir, faces_dir):
        self.faces_dir = faces_dir
        self.detector = None
        self.recognizer = None
        self.known = []          # [(file name, embedding)]
        self.faces_stamp = None
        haar = cv2.data.haarcascades
        self.cascade = cv2.CascadeClassifier(os.path.join(haar, "haarcascade_frontalface_default.xml"))
        self.eyes = cv2.CascadeClassifier(os.path.join(haar, "haarcascade_eye.xml"))
        yunet = os.path.join(models_dir, YUNET_FILE)
        sface = os.path.join(models_dir, SFACE_FILE)
        try:
            if os.path.isfile(yunet) and os.path.isfile(sface):
                self.detector = cv2.FaceDetectorYN.create(yunet, "", (320, 240), 0.8, 0.3, 50)
                self.recognizer = cv2.FaceRecognizerSF.create(sface, "")
        except Exception:
            self.detector = None
            self.recognizer = None

    def _reload_known(self):
        """Re-read the enrolled face pictures when the folder changes."""
        try:
            stamp = (os.path.getmtime(self.faces_dir), len(os.listdir(self.faces_dir)))
        except OSError:
            stamp = None
        if stamp == self.faces_stamp:
            return
        self.faces_stamp = stamp
        self.known = []
        if stamp is None or self.recognizer is None:
            return
        for name in sorted(os.listdir(self.faces_dir)):
            img = cv2.imread(os.path.join(self.faces_dir, name))
            if img is None:
                continue
            h, w = img.shape[:2]
            self.detector.setInputSize((w, h))
            _, found = self.detector.detect(img)
            if found is None or len(found) == 0:
                continue
            aligned = self.recognizer.alignCrop(img, found[0])
            self.known.append((name, self.recognizer.feature(aligned)))

    def _eyes_open(self, gray, x, y, w, h):
        if self.eyes.empty():
            return True
        x, y = max(0, int(x)), max(0, int(y))
        top = gray[y:y + int(h * 0.6), x:x + int(w)]
        if top.size == 0:
            return False
        found = self.eyes.detectMultiScale(top, scaleFactor=1.1, minNeighbors=4, minSize=(12, 12))
        return len(found) >= 1

    def look(self, frame):
        """Return None (no face) or {"file", "known", "eyes_open"} for the clearest face."""
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        if self.recognizer is not None:
            self._reload_known()
            h, w = frame.shape[:2]
            self.detector.setInputSize((w, h))
            _, found = self.detector.detect(frame)
            if found is None or len(found) == 0:
                return None
            face = max(found, key=lambda f: f[2] * f[3])
            eyes = self._eyes_open(gray, face[0], face[1], face[2], face[3])
            best_file, best_score = "", 0.0
            if self.known:
                feat = self.recognizer.feature(self.recognizer.alignCrop(frame, face))
                for name, ref in self.known:
                    score = self.recognizer.match(feat, ref, cv2.FaceRecognizerSF_FR_COSINE)
                    if score > best_score:
                        best_file, best_score = name, score
            known = best_score >= SFACE_MATCH
            return {"file": best_file if known else "", "known": known, "eyes_open": eyes}
        if self.cascade.empty():
            return None
        faces = self.cascade.detectMultiScale(gray, scaleFactor=1.15, minNeighbors=5, minSize=(40, 40))
        if len(faces) == 0:
            return None
        x, y, w, h = max(faces, key=lambda f: f[2] * f[3])
        return {"file": "", "known": False, "eyes_open": self._eyes_open(gray, x, y, w, h)}



# ---- Radar target classification -------------------------------------------------------------

DETECT_MIN_SCORE = 0.45
# Brightness (mean grey level in percent, 0-100) below which the camera cannot tell what it sees.
DARK_LUX = 8.0
EFFICIENTDET_FILE = "efficientdet_lite0.tflite"
YOLO_FILE = "yolov8n.onnx"
# COCO, 0-based (the 80-class list that YOLOv8 and EfficientDet-Lite use).
COCO_PERSON, COCO_CAT, COCO_DOG = 0, 15, 16


def classify_decision(detections, person_evidence, lux):
    """Pure decision: which kind of target is it? Returns (target, score).

    detections       list of (label, score) from an object detector, label in
                     person / dog / cat / other; None when no detector model is installed
    person_evidence  True / False from the fallback detectors (face, hands, HOG people);
                     None when none of them could run
    lux              brightness 0-100 (mean grey level in percent)
    Targets: person, dog, cat, other, unknown_dark.
    """
    dark = lux is not None and lux < DARK_LUX
    if detections is not None:
        best = {}
        for label, score in detections:
            if score >= DETECT_MIN_SCORE and score > best.get(label, 0.0):
                best[label] = score
        # A person wins over a pet that is in the picture too.
        for label in ("person", "dog", "cat"):
            if label in best:
                return label, round(float(best[label]), 3)
        if "other" in best:
            return "other", round(float(best["other"]), 3)
        return ("unknown_dark", 0.5) if dark else ("other", 0.5)
    if person_evidence:
        return "person", 0.7
    if dark:
        return "unknown_dark", 0.5
    return "other", 0.5


class ObjectDetector:
    """EfficientDet-Lite0 (TFLite) or YOLOv8n (ONNX) when the model file is there. Each import is optional."""

    def __init__(self, models_dir):
        self.kind = None
        self.interp = None
        self.net = None
        tflite = os.path.join(models_dir, EFFICIENTDET_FILE)
        onnx = os.path.join(models_dir, YOLO_FILE)
        if os.path.isfile(tflite):
            try:
                try:
                    from tflite_runtime.interpreter import Interpreter
                except ImportError:
                    try:
                        from ai_edge_litert.interpreter import Interpreter
                    except ImportError:
                        from tensorflow.lite.python.interpreter import Interpreter
                self.interp = Interpreter(model_path=tflite)
                self.interp.allocate_tensors()
                self.kind = "tflite"
            except Exception:
                self.interp = None
        if self.kind is None and os.path.isfile(onnx):
            try:
                self.net = cv2.dnn.readNetFromONNX(onnx)
                self.kind = "onnx"
            except Exception:
                self.net = None

    def ok(self):
        return self.kind is not None

    @staticmethod
    def _label(coco_id):
        return {COCO_PERSON: "person", COCO_CAT: "cat", COCO_DOG: "dog"}.get(int(coco_id), "other")

    def detect(self, frame):
        """[(label, score)] for one frame, or None when it could not run."""
        try:
            if self.kind == "tflite":
                return self._detect_tflite(frame)
            if self.kind == "onnx":
                return self._detect_onnx(frame)
        except Exception:
            return None
        return None

    def _detect_tflite(self, frame):
        inp = self.interp.get_input_details()[0]
        h, w = int(inp["shape"][1]), int(inp["shape"][2])
        rgb = cv2.cvtColor(cv2.resize(frame, (w, h)), cv2.COLOR_BGR2RGB)
        data = np.expand_dims(rgb, 0)
        data = data.astype(inp["dtype"])
        self.interp.set_tensor(inp["index"], data)
        self.interp.invoke()
        outs = [self.interp.get_tensor(o["index"]) for o in self.interp.get_output_details()]
        # The usual order is boxes, classes, scores, count. Find them by shape, not by position.
        scores = classes = None
        for o in outs:
            a = np.squeeze(o)
            if a.ndim == 1 and a.size > 1:
                if a.max() <= 1.0 and a.min() >= 0.0 and scores is None:
                    scores = a
                elif classes is None:
                    classes = a
        if scores is None or classes is None:
            return []
        return [(self._label(c), float(sc)) for c, sc in zip(classes, scores) if sc >= DETECT_MIN_SCORE]

    def _detect_onnx(self, frame):
        blob = cv2.dnn.blobFromImage(frame, 1 / 255.0, (640, 640), swapRB=True, crop=False)
        self.net.setInput(blob)
        out = np.squeeze(self.net.forward())          # (84, 8400): 4 box values, then 80 class scores
        if out.ndim != 2:
            return []
        if out.shape[0] > out.shape[1]:
            out = out.T
        cls = out[4:, :]
        best_id = cls.argmax(axis=0)
        best = cls.max(axis=0)
        keep = best >= DETECT_MIN_SCORE
        return [(self._label(i), float(s)) for i, s in zip(best_id[keep], best[keep])]


class TargetClassifier:
    """Looks at one frame: object detector if installed, else face / hands / HOG for 'person'."""

    def __init__(self, models_dir, faces, hands=None):
        self.detector = ObjectDetector(models_dir)
        self.faces = faces
        self.hands = hands
        self.hog = None

    def _person_evidence(self, frame):
        """True / False when at least one fallback detector ran, None when none could."""
        ran = False
        try:
            if self.faces is not None:
                ran = True
                if self.faces.look(frame) is not None:
                    return True
        except Exception:
            pass
        try:
            if self.hands is not None:
                ran = True
                res = self.hands.process(cv2.cvtColor(frame, cv2.COLOR_BGR2RGB))
                if res.multi_hand_landmarks:
                    return True
        except Exception:
            pass
        try:
            if self.hog is None:
                self.hog = cv2.HOGDescriptor()
                self.hog.setSVMDetector(cv2.HOGDescriptor_getDefaultPeopleDetector())
            ran = True
            small = cv2.resize(frame, (320, 240))
            rects, weights = self.hog.detectMultiScale(small, winStride=(8, 8), padding=(8, 8), scale=1.05)
            if len(rects) > 0:
                return True
        except Exception:
            pass
        return False if ran else None

    def classify(self, frame):
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        lux = float(np.mean(gray)) / 255.0 * 100.0
        detections = self.detector.detect(frame) if self.detector.ok() else None
        evidence = None
        if detections is None:
            evidence = self._person_evidence(frame)
        return classify_decision(detections, evidence, lux)


def classify_image(path, models_dir):
    """`--classify-target IMAGE`: print one JSON line. Exit 0, or 2 when it cannot be checked."""
    img = cv2.imread(path)
    if img is None:
        return 2
    try:
        target, score = TargetClassifier(models_dir, FaceEngine(models_dir, os.path.join(models_dir, "faces"))).classify(img)
    except Exception:
        return 2
    emit({"event": "verify", "target": target, "score": score})
    return 0


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--check-face":
        sys.exit(check_face(sys.argv[2]))
    if len(sys.argv) >= 3 and sys.argv[1] == "--classify-target":
        models = sys.argv[3] if len(sys.argv) > 3 else os.path.join(os.environ.get("HOMEPOD_DATA", ""), "models")
        sys.exit(classify_image(sys.argv[2], models))
    ap = argparse.ArgumentParser()
    ap.add_argument("--data-dir", required=True)
    ap.add_argument("--models-dir", default="")
    ap.add_argument("--idle-fps", type=int, default=10)
    ap.add_argument("--active-fps", type=int, default=30)
    ap.add_argument("--camera", type=int, default=0)
    args = ap.parse_args()

    os.makedirs(args.data_dir, exist_ok=True)
    latest_path = os.path.join(args.data_dir, "latest.jpg")
    live_path = os.path.join(args.data_dir, "live.jpg")
    hires_path = os.path.join(args.data_dir, "hires.jpg")
    live_flag = os.path.join(args.data_dir, "live.request")
    hires_flag = os.path.join(args.data_dir, "hires.request")
    fingers_flag = os.path.join(args.data_dir, "fingers.request")
    facefast_flag = os.path.join(args.data_dir, "facefast.request")
    verify_flag = os.path.join(args.data_dir, "verify.request")
    sleep_flag = os.path.join(args.data_dir, "camera.sleep")
    qrscan_flag = os.path.join(args.data_dir, "qrscan.request")
    qrscan_path = os.path.join(args.data_dir, "qrscan.json")
    photos_dir = os.path.join(args.data_dir, "photos")
    faces_dir = os.path.join(args.data_dir, "faces")
    os.makedirs(photos_dir, exist_ok=True)

    cam = Camera(args.camera)
    if not cam.ok():
        sys.exit(0)

    qr = cv2.QRCodeDetector()
    hands = mp.solutions.hands.Hands(
        max_num_hands=1,
        min_detection_confidence=0.65,
        min_tracking_confidence=0.6,
    ) if HAS_MEDIAPIPE else None
    models_dir = args.models_dir or os.path.join(args.data_dir, "models")
    faces = FaceEngine(models_dir, faces_dir)
    classifier = TargetClassifier(models_dir, faces, hands)
    verify_done = 0.0
    qrscan_done = 0.0

    prev_gray = None
    active_until = 0.0
    last_lux = 0.0
    last_snapshot = 0.0
    last_live = 0.0
    last_gesture_ts = 0.0
    last_qr = ("", 0.0)
    last_face_check = 0.0
    last_face_emit = ("", 0.0)
    last_motion = 0.0
    last_face_seen = 0.0
    last_beat = 0.0
    hires_done = 0.0
    fingers_done = 0.0
    steady = SteadyCount(1.0)
    meeting_hold = HoldGesture(1.2, 3.0)
    frames_seen = 0
    stats_since = time.monotonic()

    # Gesture state machines
    palm_stage = 0  # 0: idle, 1: saw closed, 2: saw open -> next closed triggers palm_cycle
    palm_stage_ts = 0.0
    saw_thumb_open_ts = 0.0
    wrist_hist = []

    while True:
        now = time.monotonic()
        wall = time.time()
        live_wanted = flag_fresh(live_flag, 5.0)
        face_fast = flag_fresh(facefast_flag, 5.0)
        finger_mode = flag_fresh(fingers_flag, 8.0) and _mtime(fingers_flag) > fingers_done
        is_active = now < active_until or live_wanted or face_fast or finger_mode
        target_fps = max(1, args.active_fps if is_active else args.idle_fps)
        t0 = now

        # Radar sees nobody (or only a pet): no frames, no vision work, until a verify request comes.
        verify_wanted = flag_fresh(verify_flag, 10.0) and _mtime(verify_flag) > verify_done
        qrscan_wanted = flag_fresh(qrscan_flag, 20.0) and _mtime(qrscan_flag) > qrscan_done
        if os.path.exists(sleep_flag) and not verify_wanted and not qrscan_wanted:
            prev_gray = None
            time.sleep(0.3)
            continue

        frame = cam.read()
        if frame is None:
            time.sleep(0.5)
            continue

        # Radar asked what is in the room: one classification per request.
        if verify_wanted:
            verify_done = wall
            try:
                target, score = classifier.classify(frame)
            except Exception:
                target, score = "other", 0.0
            emit({"event": "verify", "target": target, "score": score})

        # Frame rate of this loop, for the diagnostics tab.
        frames_seen += 1
        if now - stats_since >= 5.0:
            emit({"event": "stats", "fps": round(frames_seen / (now - stats_since), 1)})
            frames_seen = 0
            stats_since = now

        # Save live preview snapshot every ~2 seconds for web panel (#8)
        if now - last_snapshot >= 2.0:
            write_jpeg_atomic(latest_path, cv2.resize(frame, (320, 240)), 75)
            last_snapshot = now

        # Smart mirror / MJPEG stream: about 10 frames a second while somebody asks for them.
        if live_wanted and now - last_live >= 0.1:
            write_jpeg_atomic(live_path, cv2.resize(frame, (640, 480)), 70)
            last_live = now

        # One full-resolution frame per request (document scan, timelapse).
        if flag_fresh(hires_flag, 10.0) and _mtime(hires_flag) > hires_done:
            write_jpeg_atomic(hires_path, frame, 93)
            hires_done = wall

        # One on-demand QR / bar code scan (the Tools tab): keep looking until a code is found or the request goes stale.
        if qrscan_wanted:
            hit = decode_codes(frame, qr)
            if hit:
                write_json_atomic(qrscan_path, {"text": hit[0], "format": hit[1]})
                qrscan_done = time.time()

        # Lightweight motion & ambient brightness check (160x120)
        tiny = cv2.resize(frame, (160, 120))
        gray = cv2.cvtColor(tiny, cv2.COLOR_BGR2GRAY)

        if now - last_lux >= 15.0:
            lux = float(np.mean(gray)) / 255.0
            emit({"event": "ambient_lux", "level": round(lux, 3)})
            last_lux = now

        if prev_gray is not None:
            diff = cv2.absdiff(prev_gray, gray)
            motion_ratio = float(np.mean(diff > 20))
            if motion_ratio > 0.025:
                if now >= active_until:
                    emit({"event": "presence", "detected": True})
                active_until = now + 8.0
                is_active = True
                last_motion = now
        prev_gray = gray

        work = cv2.resize(frame, (320, 240)) if is_active or now - last_face_check >= 2.0 else None

        # Faces: often while somebody is there (4x a second when asked), every 2 s otherwise.
        face_every = 0.25 if face_fast else (0.5 if is_active else 2.0)
        if work is not None and now - last_face_check >= face_every:
            last_face_check = now
            seen = faces.look(work)
            if seen is not None:
                last_face_seen = now
                key = seen["file"] + ("1" if seen["eyes_open"] else "0")
                # Say it again only when something changed, or every 2 s (4x a second on request).
                if face_fast or key != last_face_emit[0] or now - last_face_emit[1] >= 2.0:
                    emit({"event": "face_detected", "name": "", **seen})
                    last_face_emit = (key, now)

        # Presence heartbeat for the desk health coach: a face lately, or movement lately.
        if now - last_beat >= 30.0:
            present = (last_face_seen > 0 and now - last_face_seen < 90.0) or (last_motion > 0 and now - last_motion < 60.0)
            emit({"event": "presence_beat", "present": bool(present)})
            last_beat = now

        if is_active and work is not None:
            # QR code check
            data, _, _ = qr.detectAndDecode(work)
            if data and (data != last_qr[0] or now - last_qr[1] > 10.0):
                emit({"event": "qr_code", "payload": data})
                last_qr = (data, now)

            # Hand gestures (MediaPipe)
            if hands is not None and (finger_mode or meeting_hold.since is not None or now - last_gesture_ts > 0.9):
                rgb = cv2.cvtColor(work, cv2.COLOR_BGR2RGB)
                res = hands.process(rgb)
                # Meeting recorder: OK sign (or three fingers) held steady for 1.2 s starts / stops it.
                pose = False
                if res.multi_hand_landmarks and not finger_mode:
                    lm0 = res.multi_hand_landmarks[0].landmark
                    pose = is_ok_sign(lm0) or is_three_fingers(lm0)
                if meeting_hold.update(pose, now):
                    emit({"event": "gesture", "name": "meeting_toggle"})
                    last_gesture_ts = now + 1.5
                    wrist_hist.clear()
                    pose = False
                if pose:
                    # While the pose is held, no other gesture is read from it.
                    wrist_hist.clear()
                    res = None
                if res is None:
                    pass
                elif res.multi_hand_landmarks and finger_mode:
                    # #14 Quick finger-count timer: 1-5 fingers held steady for about a second.
                    lm = res.multi_hand_landmarks[0].landmark
                    held = steady.update(count_fingers(lm), now)
                    if held is not None:
                        emit({"event": "finger_count", "count": held})
                        fingers_done = wall
                        last_gesture_ts = now + 2.0
                    wrist_hist.clear()
                elif finger_mode:
                    steady.update(None, now)
                elif res.multi_hand_landmarks:
                    lm = res.multi_hand_landmarks[0].landmark
                    wx, wy = lm[0].x, lm[0].y
                    wrist_hist.append((now, wx, wy))
                    wrist_hist = [(t, x, y) for (t, x, y) in wrist_hist if now - t < 0.45]

                    # Air swipe detection (L/R/U/D)
                    if len(wrist_hist) >= 4:
                        dx = wrist_hist[-1][1] - wrist_hist[0][1]
                        dy = wrist_hist[-1][2] - wrist_hist[0][2]
                        if abs(dx) > 0.28 and abs(dx) > abs(dy) * 1.6:
                            emit({"event": "gesture", "name": "swipe_left" if dx < 0 else "swipe_right"})
                            wrist_hist.clear()
                            last_gesture_ts = now
                        elif abs(dy) > 0.26 and abs(dy) > abs(dx) * 1.6:
                            emit({"event": "gesture", "name": "swipe_up" if dy < 0 else "swipe_down"})
                            wrist_hist.clear()
                            last_gesture_ts = now

                    state = detect_palm_state(lm)
                    if now - palm_stage_ts > 2.0:
                        palm_stage = 0

                    # #1 Closed -> Open -> Closed palm cycle
                    if state == "closed":
                        if palm_stage == 2:
                            emit({"event": "gesture", "name": "palm_cycle"})
                            palm_stage = 0
                            last_gesture_ts = now
                        elif palm_stage == 0:
                            palm_stage = 1
                            palm_stage_ts = now
                        # #5 Thumb open -> closed = toggle favorite
                        if now - saw_thumb_open_ts < 1.2:
                            emit({"event": "gesture", "name": "thumb_toggle"})
                            saw_thumb_open_ts = 0.0
                            last_gesture_ts = now
                    elif state == "open" and palm_stage == 1:
                        palm_stage = 2
                        palm_stage_ts = now
                    elif state == "thumb_open":
                        saw_thumb_open_ts = now
                    elif state == "peace":
                        # #6 Peace Sign -> snap max-res photo for on-screen preview
                        photo_file = os.path.join(photos_dir, f"snap_{int(time.time())}.jpg")
                        cv2.imwrite(photo_file, frame, [int(cv2.IMWRITE_JPEG_QUALITY), 92])
                        emit({"event": "gesture", "name": "peace_photo", "photo_path": photo_file})
                        last_gesture_ts = now + 1.5
                    elif state == "finger_gun":
                        # #9 Finger Gun -> silent wake
                        emit({"event": "gesture", "name": "finger_gun"})
                        last_gesture_ts = now + 1.5
                else:
                    wrist_hist.clear()

        elapsed = time.monotonic() - t0
        sleep_s = (1.0 / target_fps) - elapsed
        if sleep_s > 0:
            time.sleep(sleep_s)


def _mtime(path):
    try:
        return os.path.getmtime(path)
    except OSError:
        return 0.0


if __name__ == "__main__":
    main()
