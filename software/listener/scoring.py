"""Threshold, trigger level, and cooldown on a stream of wake-word scores."""

from __future__ import annotations

import logging
from collections import deque
from collections.abc import Mapping
from dataclasses import dataclass

log = logging.getLogger(__name__)

NEAR_MISS_RATIO = 0.6
NEAR_FRESH_S = 0.6


@dataclass(frozen=True)
class Detection:
    """One wake-word detection event."""

    word: str
    score: float
    ratio: float
    engine: str
    at_s: float


@dataclass(frozen=True)
class NearMiss:
    """One near miss recorded when score falls below NEAR_MISS_RATIO * threshold."""

    at_s: float
    peak: float
    floor: float
    base: float
    fresh: bool = True


class Trigger:
    """Tracks per-word thresholds, consecutive trigger_level steps, and stream-time cooldown."""

    def __init__(
        self,
        thresholds: Mapping[str, float],
        engine: str,
        trigger_level: int = 1,
        cooldown_s: float = 2.0,
        log_min_score: float = 0.03,
    ) -> None:
        if not thresholds:
            raise ValueError("a Trigger needs at least one wake word")
        self.thresholds = {w: float(t) for w, t in thresholds.items()}
        self.engine = engine
        self.trigger_level = max(1, int(trigger_level))
        self.cooldown_s = max(0.0, float(cooldown_s))
        self.log_min_score = float(log_min_score)
        self.scale = 1.0
        self.last_score = 0.0
        self.last_ratio = 0.0
        self.now_s = 0.0
        self._streak: dict[str, int] = dict.fromkeys(self.thresholds, 0)
        self._last_fire_s = -1e9
        self._near_peak = 0.0
        self._near_start_s = 0.0
        self.near: deque[NearMiss] = deque(maxlen=8)

    @property
    def last_fire_s(self) -> float:
        return self._last_fire_s

    def effective(self, word: str) -> float:
        return self.thresholds.get(word, min(self.thresholds.values())) * self.scale

    def restart_cooldown(self) -> None:
        self._last_fire_s = self.now_s
        for w in self._streak:
            self._streak[w] = 0

    def clear_cooldown(self) -> None:
        self._last_fire_s = -1e9

    def reset(self) -> None:
        for w in self._streak:
            self._streak[w] = 0
        self._near_peak = 0.0

    def step(self, scores: Mapping[str, float], now_s: float) -> Detection | None:
        """Process one engine step at stream time `now_s` with this step's score per word."""
        self.now_s = now_s
        above: dict[str, float] = {}
        best = 0.0
        for w, raw in scores.items():
            s = float(raw)
            best = max(best, s)
            if s >= self.log_min_score:
                log.debug("wake score %s %.3f", w, s)
            if w not in self._streak:
                continue
            if s >= self.effective(w):
                self._streak[w] += 1
                if self._streak[w] >= self.trigger_level:
                    above[w] = s
            else:
                self._streak[w] = 0
        if not above:
            self.last_score, self.last_ratio = best, 0.0
            self._near_miss(best)
            return None
        self._near_peak = 0.0
        word = max(above, key=lambda k: above[k])
        self.last_score = above[word]
        self.last_ratio = above[word] / max(self.effective(word), 1e-6)
        if now_s - self._last_fire_s < self.cooldown_s:
            return None
        self._last_fire_s = now_s
        for w in self._streak:
            self._streak[w] = 0
        log.info(
            "wake word %s detected (score %.3f, %.1fx its threshold, %s)",
            word,
            self.last_score,
            self.last_ratio,
            self.engine,
        )
        return Detection(word=word, score=self.last_score, ratio=self.last_ratio, engine=self.engine, at_s=now_s)

    def _floor(self) -> float:
        return min(self.thresholds.values()) * self.scale

    def _near_miss(self, best: float) -> None:
        floor = self._floor()
        if best >= floor * NEAR_MISS_RATIO:
            if not self._near_peak:
                self._near_start_s = self.now_s
            self._near_peak = max(self._near_peak, best)
        elif self._near_peak:
            log.info("wake word near miss (peak %.3f, threshold %.3f)", self._near_peak, floor)
            self.near.append(
                NearMiss(
                    self.now_s,
                    self._near_peak,
                    floor,
                    floor / max(self.scale, 1e-6),
                    fresh=self._near_start_s - self._last_fire_s >= NEAR_FRESH_S,
                )
            )
            self._near_peak = 0.0
