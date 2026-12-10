// ============================================================================
//  FOLD speaker – printable parts
//  openscad -D 'part="screen_shell"' -o screen_shell.stl blocks.scad
//  parts: screen_shell, screen_plate, speaker_tub, speaker_lid,
//         clamp_ring, washer, knob, screen_clip (print 4)
//  Block B = sealed speaker chamber (x > div_x) + battery bay (x < div_x).
//  Shells print outer face down; plates/lid print outside face down.
// ============================================================================
include <config.scad>
include <hinge.scad>

part = "screen_shell";

// ---------------------------------------------------------------- common block
// Rounded block, hollow, open on the inner face for a recessed plate,
// with a solid 45° spine along the hinge edge.
module block_shell(wall, plate_t) difference() {
    rbox([W, L, T], edge_r);
    difference() {
        boxp([wall, wall, wall], [W - wall, L - wall, T - plate_t + 0.01]);
        yz_extrude(-1, W + 1) offset(delta = wall) spine2d();
    }
    boxp([wall + 2, wall + 2, T - plate_t - 1], [W - wall - 2, L - lip - 2, T + 1]);   // opening
    boxp([wall, wall, T - plate_t], [W - wall, L - lip, T + 1]);                      // plate recess
}

module bumper_groove() boxp([10, -1, T - 9], [W - 10, bumper_depth, T - 9 + bumper_w]);

module plate_screws(pts, plate_t, hole_d) for (p = pts) zcyl(p, T - plate_t - 9, T + 1, hole_d);

// ================================================================ BLOCK A (screen)
// block A is flipped 180° about Y when closed, so its hinge layout is X-mirrored
module hx() translate([W, 0, 0]) mirror([1, 0, 0]) children();

pillarsA = [[6, 6], [W - 6, 6], [6, 138], [W - 6, 138]];   // clear of the Pi ports, jack and radar

module screen_pocket()
    boxp([scr_x0 - tol, scr_v0 - tol, bezel_t], [scr_x0 + scr_pcb[0] + tol, scr_v0 + scr_pcb[1] + tol, scr_back_z + tol]);

// solid frame round the screen (sides + foot edge); the clips screw into it
module screen_frame() boxp([wallA - 0.01, wallA - 0.01, wallA - 0.01],
                           [W - wallA + 0.01, scr_v0 + scr_pcb[1], scr_back_z]);

// back-plate pillars start behind the screen, with a 45-degree chin into the corner
module pillarA(p) {
    corner = [p[0] < W / 2 ? wallA : W - wallA, p[1] < L / 2 ? wallA : p[1]];
    z0 = scr_back_z + 0.25;
    hull() { zcyl(corner, z0, z0 + 0.1, 0.2); zcyl(p, z0 + 6, T - plateA_t, 7); }
}

module screen_clip() difference() {          // part frame: screw at the origin, tongue toward +X
    hull() { boxp([-0.8, -2.5, 0], [0, 2.5, clip_t]); zcyl([4.1, 0], 0, clip_t, 5); }   // flat back to the wall
    zcyl([0, 0], -1, clip_t + 1, 2.4);
}
module screen_clips() for (p = clip_pts)
    translate([p[0], p[1], scr_back_z]) rotate([0, 0, p[0] < W / 2 ? 0 : 180]) screen_clip();

module screen_window() {
    c = scr_win_chamfer; w = scr_win[0]; h = scr_win[1];
    cx = scr_cx + scr_win_off[0]; cv = scr_cv + scr_win_off[1];
    hull() {
        boxp([cx - w / 2 - c, cv - h / 2 - c, -0.01], [cx + w / 2 + c, cv + h / 2 + c, 0]);
        boxp([cx - w / 2, cv - h / 2, c], [cx + w / 2, cv + h / 2, c + 0.01]);
    }
    boxp([cx - w / 2, cv - h / 2, -1], [cx + w / 2, cv + h / 2, bezel_t + 1]);
}

module side_labels() for (i = [0 : len(btn_v) - 1])
    multmatrix([[0, 0, 1, W - label_depth], [0, 1, 0, btn_v[i] - btn_d / 2 - 3.4], [-1, 0, 0, btn_z], [0, 0, 0, 1]])
        linear_extrude(label_depth + 1)
            text(btn_labels[i], size = label_size, font = label_font, halign = "center", valign = "center");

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
    rbox([W, L, T], edge_r);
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

// panel-mount pigtail socket: rounded slot + 2 M3 screw holes
module pigtail_cut(pt) {
    xslot([pt[0], pt[1]], pt[2], pt[3], W - wallA - 1, W + 1);
    for (s = [-1, 1]) xcyl([pt[0] + s * pt[4] / 2, pt[1]], W - wallA - 1, W + 1, pt_screw_d);
}

module vent_slots() {
    for (x = [30 : 7 : W - 32]) boxp([x, -1, 26], [x + 2, wallA + 3, 33]);     // foot edge
    for (x = [20 : 7 : W - 22]) boxp([x, L - 9, 20], [x + 2, L + 1, 30]);      // hinge edge
}

module screen_shell() difference() {
    union() {
        difference() {
            union() {
                block_shell(wallA, plateA_t);
                screen_frame();
                for (p = pillarsA) pillarA(p);
                radar_boss();
            }
            hx() hinge_relief(segs_A);
            screen_pocket();
        }
        hx() { knuckles(segs_A); a1_keys(); }
        for (p = cam_screws) zcyl(p, wallA - 0.01, cam_z, 4.5);
        for (p = mic_pts) zcyl(p, wallA - 0.01, wallA + 3, mic_tube_d + 2.4);
    }
    // hinge: rod, washer keys, hollow end of A2 + wire channel
    hx() {
        rod_hole(segs_A);
        xcyl([L, T], seg_A2[0] - 0.01, seg_A2[0] + 11, wire_bore);
        wire_channel(seg_A2[0] + 5.5);
    }
    // front: screen, camera, mics
    screen_window();
    translate([cam_x, cam_lens_v, -0.01]) cylinder(d1 = cam_face_d, d2 = cam_lens_d + 0.6, h = cam_z - cam_lens_h + 0.01);
    zcyl([cam_x, cam_lens_v], cam_z - cam_lens_h - 0.01, cam_z, cam_lens_d + 0.6);
    for (p = mic_pts) {
        zcyl(p, -1, wallA + 1, mic_d);
        translate([p[0], p[1], -0.01]) cylinder(d1 = mic_d + 2 * mic_chamfer, d2 = mic_d, h = mic_chamfer + 0.01, $fn = 32);
        zcyl(p, wallA, wallA + 4, mic_tube_d);
    }
    // sides
    for (v = btn_v) {
        xcyl([v, btn_z], W - wallA - 1, W + 1, btn_d);
        translate([W - 0.6, v, btn_z]) rotate([0, 90, 0]) cylinder(d1 = btn_d, d2 = btn_d + 1.2, h = 0.61);
    }
    side_labels();
    xcyl([enc_v, enc_z], W - wallA - 1, W + 1, enc_hole_d);                      // EC11 shaft
    xcyl([enc_v, enc_z], W - enc_recess_t, W + 1, enc_recess_d);                 // knob recess
    pigtail_cut(pt_usbc);
    pigtail_cut(pt_hdmi);
    port_notch(tol);
    radar_pocket();
    xcyl([dc_v, dc_z], -1, wallA + 1, dc_jack_d);
    bumper_groove();
    vent_slots();
    // pilot holes
    for (p = cam_screws) zcyl(p, cam_z - 6, cam_z + 0.01, 1.7);
    for (p = clip_pts) zcyl(p, scr_back_z - 6, scr_back_z + 0.01, clip_pilot_d);
    for (p = clip_pts) zcyl(p, scr_back_z, T - plateA_t, 4.4);          // screw head + driver relief
    plate_screws(pillarsA, plateA_t, 2.5);
}

function board_posts(b) = [for (x = [b[0] + b[4], b[0] + b[2] - b[4]], v = [b[1] + b[4], b[1] + b[3] - b[4]]) [x, v]];

module screen_plate() difference() {
    posts = concat(board_posts(buck), board_posts(amp));
    union() {
        boxp([wallA + tol, wallA + tol, T - plateA_t], [W - wallA - tol, L - lip - tol, T]);
        port_panel();
        for (p = posts) zcyl(p, T - plateA_t - board_post_h, T - 0.01, 6);
        difference() {                                       // NVMe Base posts, trimmed clear of the hinge spine
            for (p = pi_hole_pts) zcyl(p, base_z1, T - plateA_t + 0.01, pi_post_d);
            yz_extrude(-1, W + 1) offset(delta = wallA + tol) spine2d();
        }
    }
    for (p = posts) zcyl(p, T - plateA_t - board_post_h - 1, T - plateA_t - board_post_h + 8, 2.5);
    for (p = pi_hole_pts) zcyl(p, base_z1 - 1, T - 1, pi_pilot_d);
    for (p = pillarsA) {
        zcyl(p, T - plateA_t - 1, T + 1, 3.4);
        translate([p[0], p[1], T - 1.8]) cylinder(d1 = 3.4, d2 = 7, h = 1.81);
    }
    for (m = magnets) zcyl(m, T - magnet_t, T + 1, magnet_d);
    for (x = [pi_x0 + 12 : 6 : pi_x0 + 72])                                    // vents behind the Pi
        hull() { zcyl([x, pi_v0 + 8], T - plateA_t - 1, T + 1, 2); zcyl([x, pi_v0 + 48], T - plateA_t - 1, T + 1, 2); }
}

// ================================================================ BLOCK B (speaker)
pillarsB = [for (v = [8, L - 20], x = [8, W - 8, W / 2]) [x, v]];
spk = [W / 2, spk_v];
module ycyl(p, v0, v1, d) translate([p[0], v0, p[1]]) rotate([-90, 0, 0]) cylinder(d = d, h = v1 - v0);   // p = [x, z]

// battery bay: divider wall, cell cradles, pads for the IP2326 board
module bay_parts() {
    boxp([div_x, wallB - 0.01, wallB - 0.01], [div_x + div_t, L - wallB + 0.01, T - lidB_t]);
    for (v = cradle_v) difference() {
        boxp([wallB - 0.01, v, wallB - 0.01], [div_x + 0.01, v + cradle_t, wallB + cradle_h]);
        for (x = cell_x) ycyl([x, cell_zc], v - 1, v + cradle_t + 1, cell_d + 0.6);
    }
    for (dv = [1, ip_board[1] - 4]) boxp([wallB - 0.01, ip_v0 + dv, wallB - 0.01], [wallB + 18, ip_v0 + dv + 3, ip_z0]);
}
module bay_cuts() {
    xcyl([grommet[0], grommet[1]], div_x - 1, div_x + div_t + 1, grommet[2]);              // speaker wires
    xslot(ip_usb_c, ip_slot[0], ip_slot[1], -1, wallB + 0.01, 1);                          // IP2326 USB-C
    boxp([-1, rocker_v - rocker_cut[0] / 2, rocker_z - rocker_cut[1] / 2],
         [wallB + 1, rocker_v + rocker_cut[0] / 2, rocker_z + rocker_cut[1] / 2]);       // KCD11
    boxp([rocker_panel, rocker_v - rocker_cut[0] / 2 - 2, rocker_z - rocker_cut[1] / 2 - 2],
         [wallB + 0.01, rocker_v + rocker_cut[0] / 2 + 2, rocker_z + rocker_cut[1] / 2 + 2]);   // thin wall for the snap tabs
}
clamp_pts = [for (a = [90, 210, 330]) spk + clamp_r * [cos(a), sin(a)]];

module grille_holes() for (i = [-6 : 6], j = [-6 : 6]) {
    p = [i * grille_pitch + (j % 2) * grille_pitch / 2, j * grille_pitch * sqrt(3) / 2];
    if (norm(p) <= grille_r - grille_hole / 2)
        translate([spk[0] + p[0], spk[1] + p[1], -1]) cylinder(d = grille_hole, h = wallB, $fn = 6);
}

module speaker_tub() difference() {
    union() {
        difference() {
            union() {
                block_shell(wallB, lidB_t);
                for (p = pillarsB) zcyl(p, wallB - 0.01, T - lidB_t, 8);
                for (v = [10, L - 24]) boxp([div_x + div_t - 0.01, v - 1, wallB - 0.01], [W - 8, v + 1, wallB + 4]);   // chamber ribs
                boxp([W - 15, 8, wallB - 0.01], [W - 13, L - 20, wallB + 4]);
                bay_parts();
                for (p = clamp_pts) zcyl(p, wallB - 0.01, wallB + 1, 6);
            }
            hinge_relief(segs_B);
        }
        knuckles(segs_B);
        b1_teeth();
    }
    // hinge
    rod_hole([seg_B1, seg_B3]);
    xcyl([L, T], seg_B2[0] - 1, seg_B2[1] + 1, wire_bore);
    wire_channel((seg_B2[0] + seg_B2[1]) / 2);
    // driver: seat, gasket groove, grille, decorative rings
    zcyl(spk, wallB - seat_depth, wallB + 0.01, speaker_od + 2 * tol);
    difference() {
        zcyl(spk, wallB - seat_depth - gasket_depth, wallB, (speaker_od + speaker_cutout) / 2 + gasket_w);
        zcyl(spk, wallB - seat_depth - gasket_depth - 1, wallB + 1, (speaker_od + speaker_cutout) / 2 - gasket_w);
    }
    grille_holes();
    bay_cuts();
    for (r = [22, 25]) difference() { zcyl(spk, -1, 0.6, 2 * r + 0.8); zcyl(spk, -2, 1, 2 * r - 0.8); }
    for (p = clamp_pts) zcyl(p, 1.2, wallB + 1.1, 2.2);
    // outside details
    for (f = [[12, 12], [W - 12, 12], [12, L - 14], [W - 12, L - 14]]) zcyl(f, -1, foot_depth, foot_d);
    bumper_groove();
    plate_screws(pillarsB, lidB_t, 2.5);
}

module speaker_lid() difference() {
    union() {
        boxp([wallB + tol, wallB + tol, T - lidB_t], [W - wallB - tol, L - lip - tol, T]);
        for (v = [20, L - 34], x = [[12, div_x - 1.5], [div_x + div_t + 1.5, W - 12]])          // ribs clear of the divider
            boxp([x[0], v - 1, T - lidB_t - 2.5], [x[1], v + 1, T - lidB_t + 0.01]);
        for (x = [30, W - 30]) boxp([x - 1, 12, T - lidB_t - 2.5], [x + 1, L - 24, T - lidB_t + 0.01]);
    }
    for (p = pillarsB) {
        zcyl(p, T - lidB_t - 3, T + 1, 3.4);
        translate([p[0], p[1], T - 1.8]) cylinder(d1 = 3.4, d2 = 7, h = 1.81);
    }
    for (m = magnets) zcyl(m, T - magnet_t, T + 1, magnet_d);
}

// clamp ring presses the driver frame into its gasket seat
module clamp_ring() difference() {
    z0 = wallB - seat_depth + speaker_flange_t;
    union() {
        zcyl(spk, z0, z0 + 2.5, speaker_od + 2);
        for (p = clamp_pts) hull() { zcyl(p, z0, z0 + 2.5, 7); zcyl(spk + (p - spk) * 0.75, z0, z0 + 2.5, 7); }
    }
    zcyl(spk, z0 - 1, z0 + 4, speaker_cutout + 1);
    for (p = clamp_pts) zcyl(p, z0 - 1, z0 + 4, 2.8);
}

// ---------------------------------------------------------------- print layout
if (part == "screen_shell") screen_shell();
if (part == "screen_plate") translate([0, 0, T]) rotate([180, 0, 0]) screen_plate();
if (part == "speaker_tub")  speaker_tub();
if (part == "speaker_lid")  translate([0, 0, T]) rotate([180, 0, 0]) speaker_lid();
if (part == "clamp_ring")   clamp_ring();
if (part == "washer")       rotate([0, 90, 0]) translate([-(seg_B1[1] + teeth_h + washer_t), -L, -T]) rosette_washer();
if (part == "screen_clip")  screen_clip();
if (part == "knob")         rotate([0, 90, 0]) translate([-seg_B1[0], -L, -T]) knob();
