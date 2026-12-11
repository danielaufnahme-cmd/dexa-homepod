//! Tests of `usbdrives`.

use super::*;

const SAMPLE: &str = r#"{"blockdevices":[
  {"name":"nvme0n1","label":null,"size":"476.9G","mountpoint":null,"tran":"nvme","rm":false,"type":"disk","children":[
    {"name":"nvme0n1p1","label":"bootfs","size":"512M","mountpoint":"/boot/firmware","tran":null,"rm":false,"type":"part"},
    {"name":"nvme0n1p2","label":"rootfs","size":"476G","mountpoint":"/","tran":null,"rm":false,"type":"part"}]},
  {"name":"sda","label":null,"size":"58G","mountpoint":null,"tran":"usb","rm":true,"type":"disk","children":[
    {"name":"sda1","label":"STICK","size":"29G","mountpoint":"/run/media/pi/STICK","tran":null,"rm":true,"type":"part"},
    {"name":"sda2","label":"DATA","size":"29G","mountpoint":null,"tran":null,"rm":true,"type":"part"}]},
  {"name":"sdb","label":"BACKUP","size":"1.8T","mountpoint":"/media/pi/BACKUP","tran":"usb","rm":"1","type":"disk"},
  {"name":"sdc","label":"EVIL","size":"1G","mountpoint":"/","tran":"usb","rm":true,"type":"disk"},
  {"name":"mmcblk0","size":"32G","mountpoint":null,"tran":null,"rm":false,"type":"disk","children":[
    {"name":"mmcblk0p1","label":"x","size":"32G","mountpoint":"/mnt/card","tran":null,"rm":false,"type":"part"}]}
]}"#;

#[test]
fn only_mounted_usb_partitions_are_listed() {
    let l = parse_lsblk(SAMPLE);
    let devs: Vec<&str> = l.iter().map(|d| d.device.as_str()).collect();
    assert_eq!(devs, ["/dev/sda1", "/dev/sdb"]);
    assert_eq!(l[0].disk, "/dev/sda");
    assert_eq!(l[0].label, "STICK");
    assert_eq!(l[1].disk, "/dev/sdb");
    assert_eq!(l[1].mountpoint, "/media/pi/BACKUP");
    assert!(parse_lsblk("nope").is_empty());
    assert!(parse_lsblk(r#"{"blockdevices":[{"name":"sdz","tran":"usb","type":"disk","mountpoints":["/mnt/z"]}]}"#).len() == 1);
}

#[test]
fn eject_is_refused_while_an_import_copies() {
    crate::services::usbimport::set_busy_for_test(true);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let r = rt.block_on(eject("/dev/sda1"));
    crate::services::usbimport::set_busy_for_test(false);
    assert_eq!(r, Err(IMPORT_BUSY.to_string()));
}

#[test]
fn ejecting_is_limited_to_the_listed_drives() {
    let l = parse_lsblk(SAMPLE);
    assert!(is_listed(&l, "/dev/sda1").is_some());
    for bad in [
        "/dev/sda2",
        "/dev/nvme0n1p2",
        "/dev/sda",
        "sda1",
        "/dev/sda1 /dev/sdb",
        "/dev/../etc/passwd",
        "-b",
        "",
        "/dev/mmcblk0p1",
    ] {
        assert!(is_listed(&l, bad).is_none(), "{bad}");
    }
    assert!(
        !valid_device("/dev/sda1;rm")
            && valid_device("/dev/sda1")
            && valid_device("/dev/nvme0n1p1")
    );
}
