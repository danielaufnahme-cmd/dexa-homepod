//! Keys that are read by scripts, retired or renamed, so the validator does not complain about them.

/// Keys the example documents that a script (not Rust) reads.
pub(super) const SCRIPT_KEYS: &[(&str, &str)] = &[("desktop", "sunshine_host")];

/// Settings of features that were removed from HomePod (see delete/removed-r5/REMOVED.md). An older config.toml may still
/// hold them: they are dropped without a message.
/// `(section, "")` = the whole section.
const RETIRED: &[(&str, &str)] = &[
    ("audio", ""),
    ("qrscan", ""),
    ("wiki", ""),
    ("nettest", ""),
    ("dbmeter", ""),
    ("codes", ""),
    ("pricewatch", ""),
    ("voice_notes", ""),
    ("telegram", ""),
    ("email", "smtp_host"),
    ("email", "smtp_port"),
    ("email", "from_address"),
    ("email", "archive_mailbox"),
    // Round 8: the radar's anti-oversleep bed check.
    ("radar", "bed_check"),
];

/// Keys that got a new name: `(section, old, new)`. The old name is read as the new one, quietly; when a file has
/// both, the new one wins.
const RENAMED: &[(&str, &str, &str)] = &[
    // Round 8: the 4th button AUX_MODE is now the ACTION button (same pin).
    ("buttons", "aux_mode", "action"),
];

pub(super) fn apply_renames(table: &mut toml::Table) {
    for (section, old, new) in RENAMED {
        if let Some(toml::Value::Table(t)) = table.get_mut(*section) {
            if let Some(v) = t.remove(*old) {
                if !t.contains_key(*new) {
                    t.insert((*new).to_owned(), v);
                }
            }
        }
    }
}

pub(super) fn retired(section: &str, key: &str) -> bool {
    RETIRED.contains(&(section, "")) || RETIRED.contains(&(section, key))
}
