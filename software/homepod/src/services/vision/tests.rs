//! Tests of `vision`.

use super::events::VisionEvent;
use super::*;
use crate::bus::Event;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("homepod-vision-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(side: u32) -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        side,
        side,
        image::Rgb([180, 140, 120]),
    ));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn enrolling_needs_a_name_and_a_real_image() {
    let dir = temp_dir("reject");
    let svc = VisionService::new_in(Bus::new(), dir.clone());
    let face = png(96);

    assert!(svc.enroll("", "owner", &face).is_err(), "no name");
    assert!(svc.enroll("   ", "owner", &face).is_err(), "blank name");
    assert!(svc.enroll("Ana", "owner", &[]).is_err(), "no image");
    assert!(
        svc.enroll("Ana", "owner", b"this is not an image at all")
            .is_err(),
        "garbage bytes"
    );
    assert!(svc.enroll("Ana", "owner", &png(16)).is_err(), "too small");
    assert!(svc.enroll("Ana", "admin", &face).is_err(), "unknown role");

    assert!(svc.snapshot().users.is_empty());
    assert!(
        !dir.join("vision").join("faces").exists(),
        "nothing may be written for a rejected user"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn users_are_saved_with_their_photo_and_can_be_removed() {
    let dir = temp_dir("users");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let svc = VisionService::new_in(bus.clone(), dir.clone());

    let ana = svc.enroll(" Ana ", "owner", &png(96)).unwrap();
    let ben = svc.enroll("Ben", "", &png(900)).unwrap();
    assert_eq!((ana.name.as_str(), ana.role.as_str()), ("Ana", "owner"));
    assert_eq!(ben.role, "member");
    assert!(
        svc.enroll("ana", "member", &png(96)).is_err(),
        "same name twice"
    );

    let photo = svc.face_photo_path(&ana.id).unwrap();
    assert_eq!(
        photo,
        dir.join("vision")
            .join("faces")
            .join(format!("{}.jpg", ana.id))
    );
    assert_eq!(
        image::guess_format(&std::fs::read(&photo).unwrap()).unwrap(),
        image::ImageFormat::Jpeg
    );
    let big = image::open(svc.face_photo_path(&ben.id).unwrap()).unwrap();
    assert!(big.width() <= MAX_FACE_SIDE && big.height() <= MAX_FACE_SIDE);

    // The UI was told about the first user.
    let first = std::iter::from_fn(|| events.try_recv().ok())
        .find(|e| matches!(e, Event::VisionSettings { .. }));
    assert!(matches!(
        first,
        Some(Event::VisionSettings { users_count: 1, .. })
    ));

    // Saved in state/vision.toml and read back by a fresh service.
    let reloaded = VisionService::new_in(bus.clone(), dir.clone()).snapshot();
    assert_eq!(reloaded.users, vec![ana.clone(), ben.clone()]);
    assert!(reloaded.is_owner("ANA") && !reloaded.is_owner("Ben") && !reloaded.is_owner("Zoe"));
    assert!(reloaded.find_user("ben").is_some());

    assert!(svc.remove_user(&ana.id).unwrap());
    assert!(!svc.remove_user(&ana.id).unwrap(), "already gone");
    assert!(!photo.exists());
    assert_eq!(
        VisionService::new_in(bus, dir.clone()).snapshot().users,
        vec![ben]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_user_whose_photo_is_missing_is_dropped_on_load() {
    let dir = temp_dir("orphan");
    std::fs::create_dir_all(dir.join("state")).unwrap();
    let mut s = VisionSettings::default();
    s.users.push(RegisteredFace {
        id: "x1".into(),
        name: "Ghost".into(),
        role: "owner".into(),
        image_file: "x1.jpg".into(),
        enrolled_at: "2026-01-01T00:00:00+00:00".into(),
    });
    std::fs::write(
        dir.join("state").join("vision.toml"),
        toml::to_string(&s).unwrap(),
    )
    .unwrap();
    // The old single `owner_name` field is ignored, not an error.
    let legacy = "owner_name = \"Daniel\"\nwake_owner_only = true\n";
    assert!(
        toml::from_str::<VisionSettings>(legacy)
            .unwrap()
            .wake_owner_only
    );

    assert!(VisionService::new_in(Bus::new(), dir.clone())
        .snapshot()
        .users
        .is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn toggling_saves_and_notifies_the_ui() {
    let dir = temp_dir("toggle");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let svc = VisionService::new_in(bus.clone(), dir.clone());

    assert!(svc.toggle("wake_owner_only").unwrap());
    assert!(!svc.toggle("enabled").unwrap());
    assert!(svc.toggle("nonsense").is_err());
    assert!(matches!(
        events.try_recv(),
        Ok(Event::VisionSettings {
            wake_owner_only: true,
            enabled: true,
            ..
        })
    ));

    svc.apply_patch(VisionPatch {
        away_mode: Some(true),
        idle_fps: Some(500),
        ..Default::default()
    })
    .unwrap();
    let saved = VisionService::new_in(bus, dir.clone()).snapshot();
    assert!(saved.wake_owner_only && !saved.enabled && saved.away_mode);
    assert_eq!(saved.idle_fps, 30);
    assert_eq!(saved.gesture_map, VisionSettings::default().gesture_map);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_names_are_checked() {
    assert!(is_safe_file_name("forest.jpg"));
    for bad in [
        "", "..", "../a.jpg", "a/b.jpg", "a\\b.jpg", ".env", "a..jpg",
    ] {
        assert!(!is_safe_file_name(bad), "{bad:?}");
    }
}

#[test]
fn camera_lines_with_fields_of_removed_features_still_parse() {
    // `eyes_open` (anti-oversleep) and `present` (health coach) are still sent by the camera.
    let face: VisionEvent = serde_json::from_str(
        r#"{"event":"face_detected","name":"","known":false,"eyes_open":true}"#,
    )
    .unwrap();
    assert!(matches!(
        face,
        VisionEvent::FaceDetected { known: false, .. }
    ));
    let beat: VisionEvent =
        serde_json::from_str(r#"{"event":"presence_beat","present":true}"#).unwrap();
    assert!(matches!(beat, VisionEvent::PresenceBeat {}));
}
