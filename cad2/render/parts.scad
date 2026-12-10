// Wrapper: one electronics component at a time, in assembled position (no plug stand-ins).
// Use: openscad -D 'only="__none"' -D 'comp="screen"' -D open=50 parts.scad
include <../assembly.scad>
use <../components.scad>
comp = "";

// real port bodies only (the 40 mm stand-in block of c_ports() is left out)
module r_ports() for (p = pi_ports) {
    v = pi_v0 + p[0];
    boxp([pi_x0 - pi_port_over, v - p[1] / 2, pi_top - p[2]], [pi_x0 + p[3], v + p[1] / 2, pi_top]);
}
// charger board + its USB socket, without the plug overmould stand-in
module r_ip2326() {
    boxp([wallB + 0.8, ip_v0, ip_z0], [wallB + 0.8 + ip_board[0], ip_v0 + ip_board[1], ip_z0 + ip_board[2]]);
    boxp([wallB + 0.3, ip_usb_c[0] - ip_usb[1] / 2, ip_z0 + ip_board[2]], [wallB + 0.3 + ip_usb[0], ip_usb_c[0] + ip_usb[1] / 2, ip_z0 + ip_board[2] + ip_usb[2]]);
}
module a_comp() {
    if (comp == "screen") c_screen();
    if (comp == "pi") c_pi();
    if (comp == "nvme") c_nvme();
    if (comp == "cooler") c_cooler();
    if (comp == "header") c_header();
    if (comp == "hat") c_hat();
    if (comp == "ports") r_ports();
    if (comp == "camera") c_camera();
    if (comp == "radar") c_radar();
    if (comp == "buck") c_buck();
    if (comp == "amp") c_amp();
    if (comp == "jack") c_jack();
    if (comp == "buttons") c_buttons();
    if (comp == "encoder") c_encoder();
    if (comp == "pigtails") c_pigtails();
    if (comp == "mic_tubes") c_mic_tubes();
}
module b_comp() {
    if (comp == "driver") c_driver();
    if (comp == "cells") c_cells();
    if (comp == "ip2326") r_ip2326();
    if (comp == "bms") c_bms();
    if (comp == "rocker") c_rocker();
}
module unit2(a) {
    b_comp();
    translate([0, L, T]) rotate([-a, 0, 0]) translate([0, -L, -T]) A_frame() a_comp();
}
module placed2(a) {
    psi = a == 0 ? 0 : 90 + a / 2;
    pts = [[-L, -T], [-L, 0], [-L * cos(a), L * sin(a)], [-L * cos(a) + T * sin(a), L * sin(a) + T * cos(a)]];
    zmin = min([for (p = pts) rz(p, psi)]);
    if (a == 0) unit2(0);
    else translate([0, 0, -zmin]) rotate([psi, 0, 0]) translate([0, -L, -T]) unit2(a);
}
if (comp != "") placed2(open);
