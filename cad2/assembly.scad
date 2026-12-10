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

c_A = "#2b2d31"; c_B = "#3b3f45"; c_plate = "#202225"; c_metal = "#c9ccd1"; c_acc = "#d9a441";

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
    color(c_metal) c_buttons();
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
    show("screen_plate") color(c_plate) screen_plate();
    show("screen_clips") color(c_acc) screen_clips();
    if (components && only == "") electronicsA();
}
module blockB() {
    show("speaker_tub") color(c_B) speaker_tub();
    show("speaker_lid") color(c_plate) speaker_lid();
    show("clamp_ring") color("#888") clamp_ring();
    show("knob") color(c_acc) knob();
    show("rod") color(c_metal) xcyl([L, T], seg_B1[0] - knob_t, seg_B3[1] + 4, 4);   // M4 rod
    if (components && only == "") electronicsB();
}

module unit(a) {           // B fixed, A swung open by a about the hinge
    blockB();
    translate([0, L, T]) rotate([-a, 0, 0]) translate([0, -L, -T]) { A_frame() blockA(); show("washer") color(c_acc) rosette_washer(); }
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
