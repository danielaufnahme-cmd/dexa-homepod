// ============================================================================
//  Boxes standing in for the bought parts and their plugs.
//  Block A parts in the block A part frame, block B parts (c_cells … c_driver)
//  in the block B part frame.  Used by the preview and by check.scad; not printed.
// ============================================================================
include <config.scad>

// ---------------------------------------------------------------- block A
module c_screen() boxp([scr_x0, scr_v0, bezel_t], [scr_x0 + scr_pcb[0], scr_v0 + scr_pcb[1], scr_back_z]);
// Pi 5 PCB + low parts (ports, cooler and header are separate)
module c_pi() {
    boxp([pi_x0, pi_v0, pi_top], [pi_x0 + pi_size[0], pi_v0 + pi_size[1], pi_z1]);
    boxp([pi_x0 + 22, pi_v0 + 0.5, pi_top - pi_parts_h], [pi_x0 + pi_size[0] - 0.5, pi_v0 + pi_size[1] - 8, pi_top]);
}
// Pimoroni NVMe Base + the 2280 SSD on its underside
module c_nvme() {
    boxp([pi_x0, pi_v0, base_z1 - base_pcb_t], [pi_x0 + pi_size[0], pi_v0 + pi_size[1], base_z1]);
    boxp([pi_x0 + (pi_size[0] - ssd[0]) / 2, pi_v0 + (pi_size[1] - ssd[1]) / 2, base_z1],
         [pi_x0 + (pi_size[0] + ssd[0]) / 2, pi_v0 + (pi_size[1] + ssd[1]) / 2, base_z1 + ssd[2]]);
}
module c_cooler() boxp([pi_x0 + cooler_x, pi_v0 + cooler_v, pi_top - cooler[2]],
                       [pi_x0 + cooler_x + cooler[0], pi_v0 + cooler_v + cooler[1], pi_top - pi_parts_h]);
// 2×20 GPIO header + 12 mm stacking header, Pi PCB to HAT underside
module c_header() boxp([pi_x0 + pi_size[0] - 7 - header[0], pi_v0 + pi_size[1] - 3.5 - header[1] / 2, hat_z + 1.6],
                       [pi_x0 + pi_size[0] - 7, pi_v0 + pi_size[1] - 3.5 + header[1] / 2, pi_top]);
module c_hat() {
    boxp([hat_x0, hat_v0, hat_z], [hat_x0 + hat_size[0], hat_v0 + hat_size[1], hat_z + 1.6]);
    translate([hat_x0 + hat_size[0] / 2, hat_v0 + hat_size[1] / 2, hat_z - hat_parts[2] / 2])
        cube(hat_parts, center = true);
}
// port cluster keep-out: the USB / RJ45 bodies (into the wall cutouts) plus the
// space a plug overmould needs outside the wall
module c_ports() for (p = pi_ports) {
    v = pi_v0 + p[0];
    boxp([pi_x0 - pi_port_over, v - p[1] / 2, pi_top - p[2]], [pi_x0 + p[3], v + p[1] / 2, pi_top]);
    boxp([-40, v - p[1] / 2 - 1.5, pi_top - p[2] - 1], [-0.01, v + p[1] / 2 + 1.5, pi_top + 1]);
}
module c_camera() {
    boxp([cam_x - cam_pcb[0] / 2, cam_v0, cam_z], [cam_x + cam_pcb[0] / 2, cam_v0 + cam_pcb[1], cam_z + 3.5]);
    zcyl([cam_x, cam_lens_v], cam_z - cam_lens_h, cam_z, cam_lens_d);
}
module c_radar() translate([radar_c[0] - radar_mod[0] / 2, radar_c[1] - radar_mod[1] / 2, radar_face]) cube(radar_mod);
module c_buck() boxp([buck[0], buck[1], T - plateA_t - board_post_h - buck_h], [buck[0] + buck[2], buck[1] + buck[3], T - plateA_t - board_post_h]);
module c_amp()  boxp([amp[0], amp[1], T - plateA_t - board_post_h - amp_h], [amp[0] + amp[2], amp[1] + amp[3], T - plateA_t - board_post_h]);
module c_jack()    xcyl([dc_v, dc_z], wallA, wallA + 22, 12);
// PBS-33B on the top edge: body behind the button boss, head in its flush pocket
module c_buttons() for (x = btn_x) {
    bk = L - (btn_cap[1] - btn_proud) - btn_panel;
    translate([x, bk - btn_body_l, btn_z]) rotate([-90, 0, 0]) cylinder(d = 12, h = btn_body_l);
    translate([x, bk + 0.01, btn_z]) rotate([-90, 0, 0]) cylinder(d = btn_d - 0.4, h = btn_panel - 0.02);   // thread in the panel
    translate([x, L - (btn_cap[1] - btn_proud) + 0.01, btn_z]) rotate([-90, 0, 0]) cylinder(d = btn_cap[0], h = btn_cap[1] - 0.01);
}
// EC11: body behind the wall, bushing + D shaft through it (the hero knob is a printed part)
module c_encoder() {
    boxp([W - wallA - enc_body[0], enc_v - enc_body[1] / 2, enc_z - enc_body[2] / 2], [W - wallA, enc_v + enc_body[1] / 2, enc_z + enc_body[2] / 2]);
    xcyl([enc_v, enc_z], W - wallA - 0.01, W - wallA + enc_bush[1], enc_bush[0]);
    intersection() {    // D shaft, flat toward -z
        xcyl([enc_v, enc_z], W - wallA - 0.01, W - wallA + enc_shaft, 6.0);
        boxp([0, enc_v - 4, enc_z - 1.5], [W + 40, enc_v + 4, enc_z + 4]);
    }
    xcyl([enc_v, enc_z], W - enc_recess_t + 0.05, W - enc_recess_t + 0.05 + enc_nut[1] - 0.3, enc_nut[0] - 0.8);   // nut + washer
}
// upright panel-mount pigtail sockets: flange inside the left wall, body behind it
module c_pigtail(pt) {
    boxp([wallA + 0.05, pt[0] - pt_flange[0] / 2 + 0.1, pt[1] - pt_flange[1] / 2], [wallA + pt_flange[2], pt[0] + pt_flange[0] / 2 - 0.1, pt[1] + pt_flange[1] / 2]);
    boxp([wallA + pt_flange[2], pt[0] - pt[2] / 2, pt[1] - pt[3] / 2], [wallA + pt[4], pt[0] + pt[2] / 2, pt[1] + pt[3] / 2]);
}
module c_pigtails() { c_pigtail(pt_usbc); c_pigtail(pt_hdmi); }

// plugs: USB-C (gadget pigtail) + micro-HDMI (pigtail) under the Pi's lower edge
module c_plugs() {
    z1 = pi_top;
    boxp([pi_x0 + pi_size[0] - 17, pi_v0 - 22, z1 - 7], [pi_x0 + pi_size[0] - 6, pi_v0, z1]);    // USB-C
    boxp([pi_x0 + pi_size[0] - 32, pi_v0 - 20, z1 - 7], [pi_x0 + pi_size[0] - 21, pi_v0, z1]);   // micro-HDMI
}
// bent foam tubes from the HAT mics, between the HAT and the screen, past the
// screen's top edge and forward to the pinholes
module c_mic_tubes() for (i = [0, 1]) {
    d = mic_tube_d - 0.4; zr = hat_z - d / 2 - 0.2;
    p0 = [mic_hat[i][0], mic_hat[i][1], zr];
    p1 = [mic_pts[i][0], mic_pts[i][1], zr];
    p2 = [mic_pts[i][0], mic_pts[i][1], wallA + 4.2];
    hull() { translate(p0) sphere(d = d); translate(p1) sphere(d = d); }
    hull() { translate(p1) sphere(d = d); translate(p2) sphere(d = d); }
    zcyl(mic_pts[i], wallA + 1.5, wallA + 4.2, d);      // straight into the collar
}

// ---------------------------------------------------------------- block B
module c_cells() for (x = cell_x)
    translate([x, cell_v0, cell_zc]) rotate([-90, 0, 0]) cylinder(d = cell_d, h = cell_l);
module c_ip2326() {
    boxp([wallB + 0.8, ip_v0, ip_z0], [wallB + 0.8 + ip_board[0], ip_v0 + ip_board[1], ip_z0 + ip_board[2]]);
    boxp([wallB + 0.3, ip_usb_c[0] - ip_usb[1] / 2, ip_z0 + ip_board[2]], [wallB + 0.3 + ip_usb[0], ip_usb_c[0] + ip_usb[1] / 2, ip_z0 + ip_board[2] + ip_usb[2]]);
    // charge plug overmould through the slot
    boxp([-30, ip_usb_c[0] - 6, ip_usb_c[1] - 3], [wallB + 0.3, ip_usb_c[0] + 6, ip_usb_c[1] + 3]);
}
module c_bms() boxp([bms[0], bms[1], floorB], [bms[0] + bms[2], bms[1] + bms[3], floorB + bms[4]]);
module c_rocker() {   // v3: bezel flush in its pocket
    boxp([rocker_recess - rocker_bezel[2], rocker_v - rocker_bezel[0] / 2, rocker_z - rocker_bezel[1] / 2], [rocker_recess, rocker_v + rocker_bezel[0] / 2, rocker_z + rocker_bezel[1] / 2]);
    boxp([rocker_recess - 0.01, rocker_v - rocker_cut[0] / 2 + 0.2, rocker_z - rocker_cut[1] / 2 + 0.2], [rocker_recess + rocker_panel + rocker_depth, rocker_v + rocker_cut[0] / 2 - 0.2, rocker_z + rocker_cut[1] / 2 - 0.2]);
}
module c_driver() {
    zcyl([W / 2, spk_v], floorB - seat_depth, floorB - seat_depth + speaker_flange_t, speaker_od);
    zcyl([W / 2, spk_v], floorB, floorB - seat_depth + speaker_depth, 28);
}
