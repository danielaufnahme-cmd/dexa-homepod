// ============================================================================
//  FOLD speaker – assembly preview (not for printing)
//  open    = angle between the two blocks (0 = closed, 30…90 = tent)
//  section = true → cut through the middle (x = section_x)
// ============================================================================
include <config.scad>
include <hinge.scad>
use <blocks.scad>
use <components.scad>

open       = 50;
section    = false;
section_x  = W / 2;
components = true;
only       = "";      // export one part in its assembled position (see freecad_assembly.py)
module show(n) if (only == "" || only == n) children();

// v3 print colours: sand body, charcoal faces / plates / grille panel, amber hero knob
c_A = "#d9cdb6"; c_B = "#d9cdb6"; c_face = "#2b2c2f"; c_plate = "#34363a"; c_metal = "#c9ccd1"; c_acc = "#d99b5e";
c_fab = "#3a3b3f";

// block A in block-B coordinates when closed: turned over (180° about Y) onto B
module A_frame() translate([W, 0, 2 * T]) rotate([0, 180, 0]) children();

module electronicsA() {
    color("#0b1a2a") c_screen();
    color("#2e8b57") c_pi();
    color("#444") c_nvme();
    color("#9aa") c_cooler();
    color("#111") c_header();
    color("#c0392b") c_hat();
    color(c_metal) c_ports();
    color("#222") c_camera();
    color("#1e6") c_radar();
    color("#7a3fa0") c_buck();
    color("#1f4e9c") c_amp();
    color(c_metal) c_jack();
    color("#ece6da") c_buttons();
    color("#333") c_encoder();
    color("#333") c_pigtails();
    color("#e8c") c_mic_tubes();
}
module electronicsB() {
    color("#555") c_driver();
    color("#3a7") c_cells();
    color("#16a") c_ip2326();
    color("#16a") c_bms();
    color("#222") c_rocker();
}

module blockA() {
    show("screen_shell") color(c_A) screen_shell();
    // the same shell split at the colour change, for the renders
    if (only == "screen_shell_face") intersection() { screen_shell(); boxp([-50, -50, -50], [W + 50, L + 50, face_split]); }
    if (only == "screen_shell_body") difference() { screen_shell(); boxp([-50, -50, -50], [W + 50, L + 50, face_split]); }
    show("hero_knob") color(c_acc) hero_knob();
    show("dotsA") color("#404246") for (p = pillarsA) zcyl(p, T - screw_cap[1] + 0.05, T - 0.05, screw_cap[0] - 0.4);   // felt dots
    show("screen_plate") color(c_plate) screen_plate();
    show("screen_clips") color(c_acc) screen_clips();
    if (components && only == "") electronicsA();
}
module blockB() {
    show("speaker_tub") color(c_B) speaker_tub();
    show("speaker_lid") color(c_plate) speaker_lid();
    show("grille_panel") color(c_face) grille_panel();
    show("rod_cap") color(c_B) rod_cap();
    show("feet") color("#151515") for (p = foot_pts) zcyl(p, dot_depth - dot_h, dot_depth, dot_d);   // rubber bumper dots
    show("dotsB") color("#404246") for (p = pillarsB) zcyl(p, T - screw_cap[1] + 0.05, T - 0.05, screw_cap[0] - 0.4);
    show("clamp_ring") color("#888") clamp_ring();
    show("knob") color(c_B) knob();
    show("rod") color(c_metal) xcyl([L, T], rod_x[0], rod_x[1], 4);   // M4 rod
    if (components && only == "") electronicsB();
}

module unit(a) {           // B fixed, A swung open by a about the hinge
    blockB();
    translate([0, L, T]) rotate([-a, 0, 0]) translate([0, -L, -T]) { A_frame() blockA(); show("washer") color(c_B) rosette_washer(); }
}

// stand it up: closed lies on B's outer face, opened stands on both foot edges
function rz(p, a) = p[0] * sin(a) + p[1] * cos(a);
module placed(a) {
    psi = a == 0 ? 0 : 90 + a / 2;
    pts = [[-L, -T], [-L, 0], [-L * cos(a), L * sin(a)], [-L * cos(a) + T * sin(a), L * sin(a) + T * cos(a)]];
    zmin = min([for (p = pts) rz(p, psi)]);
    if (a == 0) unit(0);
    else translate([0, 0, -zmin]) rotate([psi, 0, 0]) translate([0, -L, -T]) unit(a);
}

if (section) intersection() { placed(open); translate([section_x, -150, -10]) cube([W, 300, 200]); }
else placed(open);
