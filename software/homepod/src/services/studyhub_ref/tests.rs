//! Tests of `studyhub_ref`.

use super::*;

#[test]
fn the_periodic_table_is_complete() {
    assert_eq!(ELEMENTS.len(), 118);
    for (i, e) in ELEMENTS.iter().enumerate() {
        assert_eq!(e.0 as usize, i + 1);
    }
    let mut syms: Vec<&str> = ELEMENTS.iter().map(|e| e.1).collect();
    syms.sort_unstable();
    syms.dedup();
    assert_eq!(syms.len(), 118);
    assert_eq!(ELEMENTS[25].1, "Fe");
    assert_eq!(period_of(118), 7);
    assert_eq!(period_of(26), 4);
    assert_eq!(element_rows(1).len(), 2);
    assert_eq!(element_rows(2).len(), 8);
    assert_eq!(element_rows(0).len(), 118);
}

#[test]
fn the_si_defining_constants_are_exact() {
    let get = |s: &str| CONSTANTS.iter().find(|c| c.1 == s).unwrap();
    assert_eq!(get("c").2, "299 792 458");
    assert_eq!(get("h").2, "6.626 070 15e-34");
    assert_eq!(get("e").2, "1.602 176 634e-19");
    assert_eq!(get("k_B").2, "1.380 649e-23");
    assert_eq!(get("N_A").2, "6.022 140 76e23");
    assert!(get("c").4 && get("h").4 && get("e").4 && get("k_B").4 && get("N_A").4);
    assert!(!get("G").4);
    assert_eq!(get("G").2, "6.674 30e-11");
}

#[test]
fn every_reference_section_has_content() {
    for (id, _) in REF_SECTIONS {
        assert!(!reference_blocks(id).is_empty(), "{id}");
    }
    assert_eq!(reference_blocks("periodic:1").len(), 3);
}

#[test]
fn the_banks_are_big_enough_and_well_formed() {
    assert!(DRILL_BANK.len() >= 40);
    assert!(ALGO_BANK.len() >= 12);
    for (q, ok, wrong) in DRILL_BANK {
        assert!(!q.is_empty() && !ok.is_empty());
        assert!(
            wrong.iter().all(|w| w != &ok),
            "{q}: a wrong answer equals the right one"
        );
        let mut all = vec![ok, wrong[0], wrong[1], wrong[2]];
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 4, "{q}: duplicate options");
    }
}
