//! Hardware self-test and Health page screens.

use super::*;

/// Fill the self-test screen from the service's list.
pub(super) fn apply_selftest(t: &Tools, v: &crate::services::selftest::SelfTestView) {
    use crate::services::selftest::Status;
    let rows: Vec<SelfRowUi> = v
        .items
        .iter()
        .map(|i| SelfRowUi {
            id: ss(&i.id),
            label: ss(&i.label),
            detail: ss(&i.detail),
            state: ss(match i.status {
                Status::Ok => "ok",
                Status::Failed | Status::Timeout => "failed",
                Status::Waiting => "waiting",
                Status::NotTested => "none",
                Status::Unavailable => "na",
            }),
            word: ss(i.status.word()),
            // The two parts started from a button: touch (opens the touch test) and the speaker tone.
            action: ss(match (i.kind.as_str(), i.status) {
                ("action", Status::NotTested) => {
                    if i.id == "touch" {
                        "Test"
                    } else {
                        "Play"
                    }
                }
                ("action", Status::Ok | Status::Failed | Status::Timeout) => "Again",
                _ => "",
            }),
        })
        .collect();
    t.set_selftest_rows(model(rows));
    t.set_selftest_summary(ss(&v.summary));
    t.set_selftest_running(v.running);
    // -80 dBFS (silence) .. -10 dBFS (loud) as 0..1.
    t.set_selftest_mic_level(
        v.mic_db
            .map_or(0.0, |db| ((db + 80.0) / 70.0).clamp(0.0, 1.0)),
    );
}

/// Fill the Health screen: the numbers and the list of problems.
pub(super) fn apply_health(t: &Tools, v: &crate::services::health::HealthView) {
    t.set_health_rows(model(
        v.problems
            .iter()
            .map(|p| HealthRowUi {
                when: ss(&p.when),
                kind: ss(&p.kind),
                text: ss(&p.text),
            })
            .collect(),
    ));
    t.set_health_stats(model(
        v.numbers
            .iter()
            .map(|(a, b)| HealthStatUi {
                title: ss(a),
                value: ss(b),
            })
            .collect(),
    ));
    t.set_health_summary(ss(&v.summary));
}
