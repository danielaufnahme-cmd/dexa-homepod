//! Shelving EQ and soft limiter applied to the speech samples.

use std::f32::consts::PI;

use super::profile::EqPreset;

#[derive(Default, Clone)]
pub(super) struct EqState {
    lp_bass: f32,
    hp_voice_lp: f32,
    pres_voice_lp: f32,
    ln_hp_lp: f32,
    ln_lp: f32,
    ln_env: f32,
}

#[inline]
fn one_pole_alpha(cutoff_hz: f32, sample_rate: u32) -> f32 {
    let nyquist = (sample_rate as f32 * 0.45).max(1.0);
    let fc = cutoff_hz.clamp(1.0, nyquist);
    1.0 - (-2.0 * PI * fc / sample_rate as f32).exp()
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= 0.8 {
        x
    } else {
        let excess = ax - 0.8;
        let compressed = 0.8 + 0.2 * (excess / (0.2 + excess));
        x.signum() * compressed
    }
}

impl EqState {
    pub(super) fn process_strided(
        &mut self,
        samples: &mut [f32],
        offset: usize,
        stride: usize,
        sample_rate: u32,
        preset: EqPreset,
    ) {
        if samples.is_empty() || sample_rate == 0 || stride == 0 || offset >= stride {
            return;
        }
        if preset == EqPreset::Normal {
            return;
        }

        match preset {
            EqPreset::Normal => {}
            EqPreset::Bass => {
                let alpha_bass = one_pole_alpha(180.0, sample_rate);
                let bass_boost = 10.0_f32.powf(4.0 / 20.0) - 1.0;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.lp_bass += alpha_bass * (x - self.lp_bass);
                    *s = soft_limit(x + bass_boost * self.lp_bass);
                }
            }
            EqPreset::Voice => {
                let alpha_hp = one_pole_alpha(120.0, sample_rate);
                let alpha_pres = one_pole_alpha(1200.0, sample_rate);
                let pres_boost = 10.0_f32.powf(3.5 / 20.0) - 1.0;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.hp_voice_lp += alpha_hp * (x - self.hp_voice_lp);
                    let hp = x - self.hp_voice_lp;
                    self.pres_voice_lp += alpha_pres * (hp - self.pres_voice_lp);
                    let high = hp - self.pres_voice_lp;
                    *s = soft_limit(hp + pres_boost * high);
                }
            }
            EqPreset::LateNight => {
                let alpha_hp = one_pole_alpha(90.0, sample_rate);
                let alpha_lp = one_pole_alpha(5500.0, sample_rate);
                let attack = 1.0 - (-1.0 / (0.005 * sample_rate as f32).max(1.0)).exp();
                let release = 1.0 - (-1.0 / (0.080 * sample_rate as f32).max(1.0)).exp();
                let threshold = 0.14_f32;
                let ratio = 3.0_f32;
                let makeup = 1.25_f32;
                for s in samples.iter_mut().skip(offset).step_by(stride) {
                    let x = *s;
                    self.ln_hp_lp += alpha_hp * (x - self.ln_hp_lp);
                    let hp = x - self.ln_hp_lp;
                    self.ln_lp += alpha_lp * (hp - self.ln_lp);
                    let band = self.ln_lp;

                    let level = band.abs();
                    let coeff = if level > self.ln_env { attack } else { release };
                    self.ln_env += coeff * (level - self.ln_env);
                    let comp_gain = if self.ln_env > threshold {
                        (threshold + (self.ln_env - threshold) / ratio) / self.ln_env
                    } else {
                        1.0
                    };
                    *s = soft_limit(band * comp_gain * makeup);
                }
            }
        }
    }
}

/// Apply a lightweight first-order shelving EQ and soft limiter in-place (the player uses `EqState` directly; tests use this).
#[cfg(test)]
pub fn apply_eq(samples: &mut [f32], sample_rate: u32, preset: EqPreset) {
    EqState::default().process_strided(samples, 0, 1, sample_rate, preset);
}
