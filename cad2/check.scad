// ============================================================================
//  Collision check: renders the overlap of two things. Empty = no collision.
//  openscad -D 'a="pi"' -D 'b="buck"' -o x.stl check.scad
// ============================================================================
include <config.scad>
include <hinge.scad>
use <blocks.scad>
use <components.scad>

a = "screen"; b = "shell"; open = 0;

module wire_path(d) {
    xb = (seg_B2[0] + seg_B2[1]) / 2; xa = seg_A2[0] + 5.5; r = 4.25;
    // direction angles in the (Y, Z) plane: block B's channel, then block A's (turns with the hinge)
    ab = 225; aa = 135 - open;
    function pt(x, s, a) = [x, L + s * cos(a), T + s * sin(a)];
    module seg(p, q) hull() { translate(p) sphere(d = d, $fn = 16); translate(q) sphere(d = d, $fn = 16); }
    seg(pt(xb, 19, ab), pt(xb, r, ab));
    seg(pt(xb, r, ab), pt(xa, r, ab));
    for (i = [0 : 5]) seg(pt(xa, r, ab + (aa - ab) * i / 6), pt(xa, r, ab + (aa - ab) * (i + 1) / 6));
    seg(pt(xa, r, aa), pt(xa, 19, aa));
}

module thing(n) {
    // block A parts (block A part frame)
    if (n == "screen")  c_screen();
    if (n == "pi")      c_pi();
    if (n == "nvme")    c_nvme();
    if (n == "cooler")  c_cooler();
    if (n == "header")  c_header();
    if (n == "hat")     c_hat();
    if (n == "ports")   c_ports();
    if (n == "camera")  c_camera();
    if (n == "radar")   c_radar();
    if (n == "buck")    c_buck();
    if (n == "amp")     c_amp();
    if (n == "jack")    c_jack();
    if (n == "buttons") c_buttons();
    if (n == "encoder") c_encoder();
    if (n == "pigtails") c_pigtails();
    if (n == "plugs")   c_plugs();
    if (n == "tubes")   c_mic_tubes();
    if (n == "clips")   screen_clips();
    if (n == "shell")   screen_shell();
    if (n == "plate")   screen_plate();
    if (n == "hero_knob") hero_knob();
    // v3: the screen needs >= 1.2 mm of skin round it; the shell vs the outer body grown by 0.01
    if (n == "skin12")  difference() { soft_body(); soft_body(1.2); }
    if (n == "outside") difference() { translate([-50, -50, -50]) cube([W + 100, L + 100, T + 100]); soft_body(); }
    if (n == "pi_stack") { c_pi(); c_nvme(); c_cooler(); c_header(); c_hat(); c_ports(); c_plugs(); }
    if (n == "others_of_pi") { c_screen(); c_camera(); c_radar(); c_buck(); c_amp(); c_jack(); c_buttons();
                               c_encoder(); c_pigtails(); screen_clips(); }
    // block B parts (block B part frame)
    if (n == "cells")   c_cells();
    if (n == "ip2326")  c_ip2326();
    if (n == "bms")     c_bms();
    if (n == "rocker")  c_rocker();
    if (n == "driver")  c_driver();
    if (n == "clamp")   clamp_ring();
    if (n == "tub")     speaker_tub();
    if (n == "lid")     speaker_lid();
    if (n == "panel")   grille_panel();
    if (n == "fabric")  fabric_skin();
    if (n == "hinge_hw") { knob(); rod_cap(); xcyl([L, T], rod_x[0], rod_x[1], 4); }
    if (n == "bay_parts") { c_cells(); c_ip2326(); c_bms(); c_rocker(); }
    // a 3.5 mm cable laid from block B, round the rod, into block A
    if (n == "wire") wire_path(3.5);
    if (n == "hinged") { speaker_tub(); speaker_lid(); thing("blockA"); xcyl([L, T], seg_B1[0], seg_B3[1], 4); }
    // whole blocks, for the closed / open check
    if (n == "blockB") { speaker_tub(); speaker_lid(); }
    if (n == "blockA") translate([0, L, T]) rotate([-open, 0, 0]) translate([0, -L, -T])
        translate([W, 0, 2 * T]) rotate([0, 180, 0]) { screen_shell(); screen_plate(); }
}
// shrink by nothing: faces that only touch give an empty or zero-volume result
intersection() { thing(a); thing(b); }
