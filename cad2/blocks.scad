// ============================================================================
//  FOLD speaker – printable parts (v3 "soft" look)
//  openscad -D 'part="screen_shell"' -o screen_shell.stl blocks.scad
//  parts: screen_shell, screen_plate, speaker_tub, speaker_lid, grille_panel,
//         clamp_ring, washer, knob, rod_cap, hero_knob, screen_clip (print 4)
//  Block B = sealed speaker chamber (x > div_x) + battery bay (x < div_x).
//  Shells print outer face down; plates/lid print outside face down.
//  Colours: shells sand; the first face_split mm of the screen shell dark
//  (filament change at that height); plate, lid, grille panel dark; hero knob amber.
// ============================================================================
include <config.scad>
include <hinge.scad>

part = "screen_shell";

// ---------------------------------------------------------------- common block
// Soft hollow block, open on the inner face for a recessed plate, with a solid
// 45° spine along the hinge edge.  The cavity follows the outer skin.
module plate_outline(d, v1) intersection() { rr2d(d); translate([-1, -1]) square([W + 2, v1 + 1]); }
module plate_cut(d, v1, z0, z1) translate([0, 0, z0]) linear_extrude(z1 - z0) plate_outline(d, v1);

module block_shell(wall, plate_t, floor) difference() {
    soft_body();
    difference() {
        intersection() { soft_body(wall); boxp([-1, -1, floor], [W + 1, L + 1, T - plate_t + 0.01]); }
        yz_extrude(-1, W + 1) offset(delta = wall) spine2d();
    }
    plate_cut(wall + 2, L - lip - 2, T - plate_t - 1, T + 1);   // opening
    plate_cut(wall, L - lip, T - plate_t, T + 1);               // plate recess
}

// rubber strip next to the inner foot corner = the table contact in tent mode (v3: moved
// from T-9 to T-4.5 so the strip actually touches; closed, it reads as part of the seam line)
module bumper_groove() boxp([14, -1, T - 1.5 - bumper_w], [W - 14, bumper_depth, T - 1.5]);

module plate_screws(pts, plate_t, hole_d) for (p = pts) zcyl(p, T - plate_t - 9, T + 1, hole_d);

// countersunk M3 head under an 8 mm felt dot (plate / lid, inner face at z = T)
module hidden_screw(p, plate_t) {
    zcyl(p, T - plate_t - 3, T + 1, 3.4);
    translate([p[0], p[1], T - screw_cap[1] - 1.5]) cylinder(d1 = 3.4, d2 = 6.4, h = 1.51);
    zcyl(p, T - screw_cap[1], T + 1, screw_cap[0]);
}

// ================================================================ BLOCK A (screen)
// block A is flipped 180° about Y when closed, so its hinge layout is X-mirrored
module hx() translate([W, 0, 0]) mirror([1, 0, 0]) children();

pillarsA = [[body_rc, body_rc], [W - body_rc, body_rc], [body_rc, L - 15], [W - body_rc, L - 15]];

module screen_pocket()
    boxp([scr_x0 - tol, scr_v0 - tol, bezel_t], [scr_x0 + scr_pcb[0] + tol, scr_top + tol, scr_back_z + tol]);

// solid frame round the screen (sides + foot edge); the clips screw into it
module screen_frame() boxp([wallA - 0.01, wallA - 0.01, wallA - 0.01], [W - wallA + 0.01, scr_top, scr_back_z]);

// back-plate pillars start behind the screen, with a 45-degree chin into the wall
module pillarA(p) {
    foot = p[1] < L / 2;
    s = [p[0] < W / 2 ? -1 : 1, -1];
    corner = foot ? p + (body_rc - wallA - 0.3) * 0.7071 * s : [p[0] < W / 2 ? wallA : W - wallA, p[1]];
    z0 = scr_back_z + 0.25;
    hull() { zcyl(corner, z0, z0 + 0.1, 0.2); zcyl(p, z0 + 6, T - plateA_t, 7); }
}

module screen_clip() difference() {          // part frame: screw at the origin, tongue toward +X
    hull() { boxp([-0.8, -2.5, 0], [0, 2.5, clip_t]); zcyl([4.1, 0], 0, clip_t, 5); }   // flat back to the wall
    zcyl([0, 0], -1, clip_t + 1, 2.4);
}
module screen_clips() for (p = clip_pts)
    translate([p[0], p[1], scr_back_z]) rotate([0, 0, p[0] < W / 2 ? 0 : 180]) screen_clip();

// v3: plain window, 2 mm lip over the glass edge (the glass border is black), no chamfer
module screen_window() translate([scr_cx, scr_cv, -1]) linear_extrude(bezel_t + 2)
    offset(r = scr_win_r) square([scr_pcb[0] - 2 * scr_lip - 2 * scr_win_r, scr_pcb[1] - 2 * scr_lip - 2 * scr_win_r], center = true);

// HLK-LD2410C: pocket open to the inside, only radar_face of plain plastic in front
module radar_box(grow) {
    s = radar_pocket;
    boxp([radar_c[0] - s[0] / 2 - grow, radar_c[1] - s[1] / 2 - grow, 0], [radar_c[0] + s[0] / 2 + grow, radar_c[1] + s[1] / 2 + grow, 1]);
}
module radar_boss()   translate([0, 0, wallA - 0.01]) scale([1, 1, radar_face + radar_pocket[2] - wallA + 0.01]) radar_box(radar_wall);
module radar_pocket() translate([0, 0, radar_face]) scale([1, 1, radar_pocket[2] + 1]) radar_box(0);

// Pi 5 USB / RJ45 openings (the ports reach into them).  They sit in a port panel
// that is part of the screen plate: the Pi goes in with the plate, so the left
// wall has an open-backed notch that the panel fills.
module port_notch(grow) boxp([-1, pi_v0 - grow, port_panel_z0 - grow], [wallA + 0.01, pi_v0 + pi_size[1] + grow, T + 1]);
module port_panel() intersection() {
    soft_body();
    difference() {
        union() {
            boxp([0, pi_v0, port_panel_z0], [wallA, pi_v0 + pi_size[1], T]);
            boxp([0, pi_v0, T - plateA_t], [wallA + tol + 0.01, pi_v0 + pi_size[1], T]);   // joins the plate
        }
        pi_port_cuts();
    }
}
module pi_port_cuts() for (p = pi_ports)
    boxp([-1, pi_v0 + p[0] - p[1] / 2 - port_clear, pi_top - p[2] - port_clear],
         [wallA + 0.01, pi_v0 + p[0] + p[1] / 2 + port_clear, pi_top + port_clear]);

// ---- top edge: 4 flush buttons + debossed icons
btn_pocket = btn_cap[1] - btn_proud;                 // pocket depth from the hinge face
btn_back   = L - btn_pocket - btn_panel;             // inner face of the button boss
module button_boss() hull() {    // 45° underside (prints without supports), clear of the vent band below
    boxp([btn_x[0] - 10, btn_back, btn_z - 7], [btn_x[3] + 10, L - wallA + 0.01, btn_z + 10]);
    boxp([btn_x[0] - 10, L - wallA - 0.01, btn_z - 7 - (L - wallA - btn_back) - 0.3], [btn_x[3] + 10, L - wallA + 0.01, btn_z - 7]);
}
module ycyl(p, v0, v1, d) translate([p[0], v0, p[1]]) rotate([-90, 0, 0]) cylinder(d = d, h = v1 - v0);   // p = [x, z]
module button_cuts() for (x = btn_x) {
    ycyl([x, btn_z], btn_back - 1, L + 1, btn_d);
    ycyl([x, btn_z], L - btn_pocket, L + 1, btn_cap[0] + 1.0);
}
// 2-D icons (about 4.4 mm): power, mic mute, mode, action (user-assignable)
module icon(i) {
    if (i == 0) { difference() { circle(r = 2.1, $fn = 40); circle(r = 1.45, $fn = 40); polygon([[0, 0], [-1.6, 2.6], [1.6, 2.6]]); }
                  translate([-0.3, -0.2]) square([0.6, 2.6]); }
    if (i == 1) { hull() { translate([0, 0.9]) circle(r = 0.75, $fn = 20); translate([0, 2.0]) circle(r = 0.75, $fn = 20); }
                  difference() { translate([0, 1.2]) circle(r = 1.6, $fn = 40); translate([0, 1.2]) circle(r = 1.05, $fn = 40); translate([-2, 1.2]) square([4, 2]); }
                  translate([-0.3, -2.2]) square([0.6, 1.9]);
                  translate([0, 0.2]) rotate(45) square([0.55, 5.6], center = true); }
    if (i == 2) for (y = [-1.3, 0, 1.3]) square([4.2, 0.6], center = true);
    if (i == 3) polygon([for (k = [0 : 9]) let(r = k % 2 == 0 ? 2.3 : 1.0, a = 90 + k * 36) [r * cos(a), r * sin(a)]]);   // action: star
}
// deboss on the hinge face (y = L); icon "up" points to the barrel (+z), reads from outside
module button_icons() for (i = [0 : 3])
    multmatrix([[1, 0, 0, btn_x[i] + icon_dx], [0, 0, -1, L + 1], [0, 1, 0, btn_z], [0, 0, 0, 1]])
        linear_extrude(icon_depth + 1) mirror([1, 0]) scale(icon_scale) icon(i);

// ---- left wall: upright pigtail sockets in slide-in channels (flange inside the wall)
module pt_channel(pt) {
    fw = pt_flange[0]; fh = pt_flange[1]; ft = pt_flange[2];
    z0 = pt[1] - fh / 2 - 0.3; z1 = T - plateA_t - 0.3; xo = wallA + ft + 0.3;
    for (s = [-1, 1]) {
        hull() { boxp([wallA - 0.01, pt[0] + s * (fw / 2 + 0.2), z0], [xo + 1.2, pt[0] + s * (fw / 2 + 1.4), z1]); }
        boxp([xo, min(pt[0] + s * (fw / 2 - pt_lip), pt[0] + s * (fw / 2 + 1.4)), z0],
             [xo + 1.2, max(pt[0] + s * (fw / 2 - pt_lip), pt[0] + s * (fw / 2 + 1.4)), z1]);
    }
    boxp([wallA - 0.01, pt[0] - fw / 2 - 1.4, z0 - 1.5], [xo + 1.2, pt[0] + fw / 2 + 1.4, z0]);   // bottom stop
}
module pt_slot(pt) xslot([pt[0], pt[1]], pt[5], pt[6], -1, wallA + 0.01, 1.5);
// keeper tab on the plate: holds each flange down in its channel
module pt_keeper(pt) boxp([wallA + 0.2, pt[0] - 3, pt[1] + pt_flange[1] / 2 + 0.3], [wallA + pt_flange[2] + 0.1, pt[0] + 3, T - plateA_t + 0.01]);

// ---- v2 vents, restyled: round-ended slots, same count, pitch, band and area
module vent_row(n, x0, f, y0, y1) for (i = [0 : n - 1]) let(x = x0 + i * f[1])
    hull() for (z = [f[4] + (f[5] - f[4]) / 2 - (f[3] - f[2]) / 2, f[4] + (f[5] - f[4]) / 2 + (f[3] - f[2]) / 2]) ycyl([x, z], y0, y1, f[2]);
module vent_slots() {
    vent_row(vent_foot[0], W / 2 - (vent_foot[0] - 1) * vent_foot[1] / 2, vent_foot, -1, wallA + 3);       // foot edge
    vent_row(vent_hinge[0], W / 2 - (vent_hinge[0] - 1) * vent_hinge[1] / 2, vent_hinge, L - vent_hinge_depth, L + 1);   // hinge edge
}

module screen_shell() difference() {
    union() {
        difference() {
            union() {
                block_shell(wallA, plateA_t, wallA);
                intersection() {
                    soft_body();
                    union() {
                        screen_frame();
                        for (p = pillarsA) pillarA(p);
                        radar_boss();
                        for (p = cam_screws) zcyl(p, wallA - 0.01, cam_z, 4.5);
                        for (p = mic_pts) zcyl(p, wallA - 0.01, wallA + 3, mic_tube_d + 2.4);
                        button_boss();
                        pt_channel(pt_usbc); pt_channel(pt_hdmi);
                    }
                }
            }
            hx() hinge_relief(segs_A);
            screen_pocket();
        }
        hx() { knuckles(segs_A); a1_keys(); }
    }
    // hinge: rod, washer keys, hollow end of A2 + wire channel
    hx() {
        rod_hole(segs_A);
        xcyl([L, T], seg_A2[0] - 0.01, seg_A2[0] + 11, wire_bore);
        wire_channel(seg_A2[0] + 5.5);
    }
    // front: screen, camera, mics (one line)
    screen_window();
    zcyl([cam_x, cam_lens_v], -1, cam_z - cam_lens_h + 0.01, cam_face_d);
    zcyl([cam_x, cam_lens_v], cam_z - cam_lens_h - 0.01, cam_z, cam_lens_d + 0.6);
    for (p = mic_pts) { zcyl(p, -1, wallA + 1, mic_d); zcyl(p, wallA, wallA + 4, mic_tube_d); }
    // top edge
    button_cuts();
    button_icons();
    // right side: EC11 under the hero knob
    xcyl([enc_v, enc_z], W - wallA - 1, W + 1, enc_hole_d);
    xcyl([enc_v, enc_z], W - enc_recess_t, W + 1, enc_recess_d);
    // left side: pigtail plug slots, Pi port notch, DC jack
    pt_slot(pt_usbc); pt_slot(pt_hdmi);
    port_notch(tol);
    xcyl([dc_v, dc_z], -1, wallA + 1, dc_jack_d);
    radar_pocket();
    bumper_groove();
    vent_slots();
    // pilot holes
    for (p = cam_screws) zcyl(p, cam_z - 6, cam_z + 0.01, 1.7);
    for (p = clip_pts) zcyl(p, scr_back_z - 6, scr_back_z + 0.01, clip_pilot_d);
    for (p = clip_pts) zcyl(p, scr_back_z, T - plateA_t, 4.4);          // screw head + driver relief
    plate_screws(pillarsA, plateA_t, 2.5);
}

function board_posts(b) = [for (x = [b[0] + b[4], b[0] + b[2] - b[4]], v = [b[1] + b[4], b[1] + b[3] - b[4]]) [x, v]];

module slot_field(f, z0, z1) for (x = [f[0] : vent_pitch : f[1]])
    hull() { zcyl([x, f[2]], z0, z1, 2); zcyl([x, f[3]], z0, z1, 2); }

module screen_plate() difference() {
    posts = concat(board_posts(buck), board_posts(amp));
    union() {
        translate([0, 0, T - plateA_t]) linear_extrude(plateA_t) plate_outline(wallA + tol, L - lip - tol);
        port_panel();
        for (p = posts) zcyl(p, T - plateA_t - board_post_h, T - 0.01, 6);
        difference() {                                       // NVMe Base posts, trimmed clear of the hinge spine
            for (p = pi_hole_pts) zcyl(p, base_z1, T - plateA_t + 0.01, pi_post_d);
            yz_extrude(-1, W + 1) offset(delta = wallA + tol) spine2d();
        }
        pt_keeper(pt_usbc); pt_keeper(pt_hdmi);
    }
    for (p = posts) zcyl(p, T - plateA_t - board_post_h - 1, T - plateA_t - board_post_h + 8, 2.5);
    for (p = pi_hole_pts) zcyl(p, base_z1 - 1, T - 1, pi_pilot_d);
    for (p = pillarsA) hidden_screw(p, plateA_t);
    for (m = magnets) zcyl(m, T - magnet_t, T + 1, magnet_d);
    for (f = vent_fields) slot_field(f, T - plateA_t - 1, T + 1);     // vents face the inside of the tent
}

// ================================================================ BLOCK B (speaker)
pillarsB = [for (v = [body_rc, L - 20], x = [body_rc, W - body_rc, W / 2]) [x, v]];
spk = [W / 2, spk_v];

// battery bay: divider wall, cell cradles, pads for the IP2326 board
module bay_parts() {
    boxp([div_x, wallB - 0.01, floorB - 0.01], [div_x + div_t, L - wallB + 0.01, T - lidB_t]);
    for (v = cradle_v) difference() {
        boxp([wallB - 0.01, v, floorB - 0.01], [div_x + 0.01, v + cradle_t, floorB + cradle_h]);
        for (x = cell_x) ycyl([x, cell_zc], v - 1, v + cradle_t + 1, cell_d + 0.6);
    }
    for (dv = [1, ip_board[1] - 4]) boxp([wallB - 0.01, ip_v0 + dv, floorB - 0.01], [wallB + 18, ip_v0 + dv + 3, ip_z0]);
    // panel behind the flush rocker pocket
    boxp([wallB - 0.01, rocker_v - rocker_cut[0] / 2 - 2.5, rocker_z - rocker_cut[1] / 2 - 2.5],
         [rocker_recess + rocker_panel, rocker_v + rocker_cut[0] / 2 + 2.5, rocker_z + rocker_cut[1] / 2 + 2.5]);
}
module bay_cuts() {
    xcyl([grommet[0], grommet[1]], div_x - 1, div_x + div_t + 1, grommet[2]);              // speaker wires
    xslot(ip_usb_c, ip_slot[0], ip_slot[1], -1, wallB + 0.01, 1);                          // IP2326 USB-C
    boxp([-1, rocker_v - rocker_cut[0] / 2, rocker_z - rocker_cut[1] / 2],
         [rocker_recess + rocker_panel + 1, rocker_v + rocker_cut[0] / 2, rocker_z + rocker_cut[1] / 2]);   // KCD11
    boxp([-1, rocker_v - rocker_bezel[0] / 2 - 0.3, rocker_z - rocker_bezel[1] / 2 - 0.3],
         [rocker_recess, rocker_v + rocker_bezel[0] / 2 + 0.3, rocker_z + rocker_bezel[1] / 2 + 0.3]);       // flush pocket
}
clamp_pts = [for (a = [90, 210, 330]) spk + clamp_r * [cos(a), sin(a)]];

module grille_holes() for (i = [-6 : 6], j = [-6 : 6]) {
    p = [i * grille_pitch + (j % 2) * grille_pitch / 2, j * grille_pitch * sqrt(3) / 2];
    if (norm(p) <= grille_r - grille_hole / 2)
        translate([spk[0] + p[0], spk[1] + p[1], face_split - 1]) cylinder(d = grille_hole, h = floorB - face_split + 2, $fn = 6);
}

module speaker_tub() difference() {
    union() {
        difference() {
            union() {
                block_shell(wallB, lidB_t, floorB);
                intersection() {
                    soft_body();
                    union() {
                        for (p = pillarsB) zcyl(p, floorB - 0.01, T - lidB_t, p[0] == W / 2 ? 8 : 12.6);
                        for (v = [12, L - 24]) boxp([div_x + div_t - 0.01, v - 1, floorB - 0.01], [W - 8, v + 1, floorB + 4]);   // chamber ribs
                        boxp([W - 15, 8, floorB - 0.01], [W - 13, L - 20, floorB + 4]);
                        bay_parts();
                        for (p = clamp_pts) zcyl(p, floorB - 0.01, floorB + 1, 6);
                    }
                }
            }
            hinge_relief(segs_B);
        }
        knuckles(segs_B);
        b1_teeth();
    }
    boxp([-1, -1, -1], [W + 1, L + 1, face_split]);        // the outer 3.2 mm is the grille panel
    // hinge
    rod_hole([seg_B1, seg_B3]);
    xcyl([L, T], seg_B2[0] - 1, seg_B2[1] + 1, wire_bore);
    wire_channel((seg_B2[0] + seg_B2[1]) / 2);
    // driver: seat, gasket groove, grille
    zcyl(spk, floorB - seat_depth, floorB + 0.01, speaker_od + 2 * tol);
    difference() {
        zcyl(spk, floorB - seat_depth - gasket_depth, floorB, (speaker_od + speaker_cutout) / 2 + gasket_w);
        zcyl(spk, floorB - seat_depth - gasket_depth - 1, floorB + 1, (speaker_od + speaker_cutout) / 2 - gasket_w);
    }
    grille_holes();
    bay_cuts();
    for (p = clamp_pts) zcyl(p, floorB - 2.5, floorB + 1.1, 2.2);
    for (p = peg_pts) zcyl(p, face_split - 1, face_split + peg_l + 0.4, peg_d + 0.2);   // blind: the chamber stays sealed
    bumper_groove();
    plate_screws(pillarsB, lidB_t, 2.5);
}

module speaker_lid() difference() {
    union() {
        translate([0, 0, T - lidB_t]) linear_extrude(lidB_t) plate_outline(wallB + tol, L - lip - tol);
        for (v = [20, L - 34], x = [[14, div_x - 1.5], [div_x + div_t + 1.5, W - 14]])          // ribs clear of the divider
            boxp([x[0], v - 1, T - lidB_t - 2.5], [x[1], v + 1, T - lidB_t + 0.01]);
        for (x = [30, W - 30]) boxp([x - 1, 16, T - lidB_t - 2.5], [x + 1, L - 26, T - lidB_t + 0.01]);
    }
    for (p = pillarsB) hidden_screw(p, lidB_t);
    for (m = magnets) zcyl(m, T - magnet_t, T + 1, magnet_d);
}

// ---- grille panel: printed charcoal grille, fills the outer face_split mm of block B and
// follows the body round-over; 6 pegs press into blind holes in the tub.  Honeycomb
// pockets over the whole face; over the driver they go through into a back plenum.
module panel_env(d, z0, z1) intersection() { skin_slab(0, face_split, d); boxp([-1, -1, z0], [W + 1, L + 1, z1]); }
g_in = face_inset0 + fab_gap + grille_rim;                     // hole field inset
function g_inside(p, m) = let(q = [min(max(p[0], g_in + grille_fr), W - g_in - grille_fr),
                                   min(max(p[1], g_in + grille_fr), L - g_in - grille_fr)])
    norm(p - q) <= grille_fr - m;
function near(p, pts, r) = len([for (c = pts) if (norm(p - c) < r) 1]) > 0;
g_ny = ceil(L / (grille_hp * sqrt(3) / 2)); g_nx = ceil(W / grille_hp);
g_pts = [for (j = [-g_ny : g_ny], i = [-g_nx : g_nx])
         let(p = [W / 2 + (i + (abs(j) % 2) / 2) * grille_hp, L / 2 + j * grille_hp * sqrt(3) / 2])
         if (g_inside(p, grille_hd / 2 + 0.3) && !near(p, foot_pts, dot_d / 2 + 1.6)) p];
module g_hex(p) translate(p) rotate(30) circle(d = grille_hd, $fn = 6);
module grille_panel() difference() {
    union() {
        panel_env(fab_gap, 0, face_split);
        for (p = peg_pts) zcyl(p, face_split - 0.01, face_split + peg_l, peg_d);
    }
    translate([0, 0, -1]) linear_extrude(1 + grille_shallow) for (p = g_pts) g_hex(p);
    translate([0, 0, grille_shallow - 0.01]) linear_extrude(grille_blind - grille_shallow + 0.01)
        for (p = g_pts) if (!near(p, peg_pts, peg_d / 2 + 2)) g_hex(p);
    zcyl(spk, face_split - plenum_t, face_split + 1, 2 * plenum_r);       // plenum: holes inside it go through
    for (p = foot_pts) zcyl(p, -1, dot_depth, dot_d + 0.4);               // bumper dot seats
}
// the old cloth (v3.0), no longer a part
module fabric_skin() difference() {
    panel_env(fab_gap, 0, face_split - 0.05);
    panel_env(fab_gap + 0.6, 0.6, face_split + 1);
}

// clamp ring presses the driver frame into its gasket seat
module clamp_ring() difference() {
    z0 = floorB - seat_depth + speaker_flange_t;
    union() {
        zcyl(spk, z0, z0 + 2.5, speaker_od + 2);
        for (p = clamp_pts) hull() { zcyl(p, z0, z0 + 2.5, 7); zcyl(spk + (p - spk) * 0.75, z0, z0 + 2.5, 7); }
    }
    zcyl(spk, z0 - 1, z0 + 4, speaker_cutout + 1);
    for (p = clamp_pts) zcyl(p, z0 - 1, z0 + 4, 2.8);
}

// ---------------------------------------------------------------- hero knob (block A frame)
// EC11 under a 32 mm amber knob: soft top edge, fine flutes, D-shaft hole, clears the M7 nut
module hk_local() difference() {
    r = hk_d / 2; f = 2.2;
    rotate_extrude($fn = 120) polygon(concat([[0, 0], [r, 0], [r, hk_h - f]],
        [for (i = [1 : 8]) let(a = 90 * i / 8) [r - f + f * cos(a), hk_h - f + f * sin(a)]], [[0, hk_h]]));
    for (i = [0 : 59]) rotate(i * 6) translate([r + 0.2, 0, -1]) cylinder(d = 1.1, h = hk_h - f + 1, $fn = 8);
    translate([0, 0, -1]) cylinder(d = enc_nut[0], h = enc_nut[1] + 1, $fn = 48);        // nut + washer
    cylinder(d = enc_bush[0] + 0.6, h = enc_bush_h, $fn = 40);                          // bushing
    intersection() {                                                                    // D shaft
        cylinder(d = 6.15, h = hk_h - 0.9, $fn = 40);
        translate([-3.2, -3.2, 0]) cube([3.2 + 1.65, 6.4, hk_h]);
    }
}
hk_x0 = W - enc_recess_t + hk_gap;                   // knob back face
enc_bush_h = (W - wallA + enc_bush[1] + 0.4) - hk_x0;
module hero_knob() translate([hk_x0, enc_v, enc_z]) rotate([0, 90, 0]) hk_local();

// ---------------------------------------------------------------- print layout
if (part == "screen_shell") screen_shell();
if (part == "screen_plate") translate([0, 0, T]) rotate([180, 0, 0]) screen_plate();
if (part == "speaker_tub")  translate([0, 0, -face_split]) speaker_tub();
if (part == "speaker_lid")  translate([0, 0, T]) rotate([180, 0, 0]) speaker_lid();
if (part == "grille_panel") grille_panel();
if (part == "clamp_ring")   translate([0, 0, -(floorB - seat_depth + speaker_flange_t)]) clamp_ring();
if (part == "washer")       rotate([0, 90, 0]) translate([-(seg_B1[1] + teeth_h + washer_t), -L, -T]) rosette_washer();
if (part == "screen_clip")  screen_clip();
if (part == "knob")         rotate([0, -90, 0]) translate([-(seg_B1[0] - knob_t), -L, -T]) knob();      // outer end down
if (part == "rod_cap")      rotate([0, 90, 0]) translate([-(seg_B3[1] + cap_t), -L, -T]) rod_cap();     // outer end down
if (part == "hero_knob")    hk_local();
