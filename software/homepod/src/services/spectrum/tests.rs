//! Tests of `spectrum`.

use super::*;

fn sine(freq: f32, rate: u32, amp: f32) -> Vec<f32> {
    (0..FFT_SIZE)
        .map(|i| (2.0 * PI * freq * i as f32 / rate as f32).sin() * amp)
        .collect()
}

fn loudest(bands: &[f32; BANDS]) -> usize {
    (0..BANDS)
        .max_by(|a, b| bands[*a].total_cmp(&bands[*b]))
        .unwrap()
}

#[test]
fn fft_finds_a_pure_tone() {
    let mut re: Vec<f32> = (0..64)
        .map(|i| (2.0 * PI * 5.0 * i as f32 / 64.0).cos())
        .collect();
    let mut im = vec![0.0f32; 64];
    fft(&mut re, &mut im);
    let mags: Vec<f32> = re
        .iter()
        .zip(&im)
        .map(|(r, i)| (r * r + i * i).sqrt())
        .collect();
    assert!((mags[5] - 32.0).abs() < 0.01);
    assert!(mags
        .iter()
        .enumerate()
        .all(|(k, m)| k == 5 || k == 59 || *m < 0.01));
}

#[test]
fn tones_land_in_rising_bands_and_silence_is_flat() {
    let low = loudest(&band_energies(&sine(100.0, 44_100, 0.5), 44_100));
    let mid = loudest(&band_energies(&sine(1_000.0, 44_100, 0.5), 44_100));
    let high = loudest(&band_energies(&sine(8_000.0, 44_100, 0.5), 44_100));
    assert!(low < mid && mid < high, "{low} {mid} {high}");
    assert!(low <= 2 && high >= 13);
    assert!(band_energies(&[0.0; FFT_SIZE], 44_100)
        .iter()
        .all(|v| *v == 0.0));
}

#[test]
fn levels_stay_in_range_follow_volume_and_fall_back_to_zero() {
    let mut lv = Leveller::default();
    let loud = band_energies(&sine(1_000.0, 44_100, 0.8), 44_100);
    let quiet = band_energies(&sine(1_000.0, 44_100, 0.01), 44_100);
    let band = loudest(&loud);
    let out = lv.update(&loud);
    assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(out[band] > 0.95);

    // Much quieter music still fills the bar once the reference has settled.
    let mut out = out;
    for _ in 0..2_000 {
        out = lv.update(&quiet);
    }
    assert!(out[band] > 0.9, "quiet level {}", out[band]);

    let mut steps = 0;
    while lv.decay() {
        steps += 1;
        assert!(steps < 100);
    }
    assert!(lv.shown().iter().all(|v| *v == 0.0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playing_audio_shows_up_as_band_levels() {
    let dir = std::env::temp_dir().join(format!("homepod-spectrum-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = crate::bus::Bus::new();
    let st = crate::services::ServiceState::new_for_test(
        bus.clone(),
        Arc::new(crate::config::Config::default()),
        dir.clone(),
    );
    spawn(&tokio::runtime::Handle::current());
    st.music
        .play_sleep_sound(crate::services::music::SleepSoundKind::BrownNoise, None)
        .unwrap();

    let got = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let levels = levels();
            if levels.iter().any(|v| *v > 0.2) {
                return levels;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("band levels while audio plays");
    assert!(got.iter().all(|v| (0.0..=1.0).contains(v)));
    st.music.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
