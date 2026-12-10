// ============================================================================
//  Dexa Homepot v2 – "FOLD" two-block speaker  ·  SHARED PARAMETERS (mm)
//
//  Two equal blocks on one hinge.  Closed = one block, screen on top.
//  Opened = an A-frame tent standing on the two blocks' far edges.
//    Block A (screen block): 7" Raspberry Pi Touch Display 2, camera, radar,
//                            Pi 5 + NVMe Base + Active Cooler + ReSpeaker,
//                            amp, buck, 4 buttons, encoder, USB-C / micro-HDMI
//                            pigtails, DC jack.
//    Block B (speaker block): sealed speaker chamber (right) + battery bay
//                            (left: 3×18650, BMS, IP2326 charger, rocker).
//
//  PART FRAME (both blocks, = print orientation):
//    X = width, Y = "v" from the far/foot edge (0) to the hinge edge (L),
//    Z = "h" from the OUTER face (0, on the print bed) to the INNER face (T).
//    Hinge axis: along X through (Y = L, Z = T).
//    "Left" = x = 0, "right" = x = W (part frame of block A).
// ============================================================================

$fn = 56;

// ---------------- Global ----------------
tol    = 0.25;
// The screen sets the face: 5 mm border on the sides and foot edge, a wider
// top border (hinge edge) that holds the camera, the radar and the mic holes.
scr_pcb    = [189.32, 120.24];  // Touch Display 2 (7") outer glass
scr_margin = 5.0;
top_margin = 28.0;
W      = scr_pcb[0] + 2 * scr_margin;                 // 199.32  (must stay <= 204)
L      = scr_margin + scr_pcb[1] + top_margin;        // 153.24
T      = 62;       // block thickness (both blocks identical)
edge_r = 4;

// ---------------- Hinge ----------------
rk        = 9;      // knuckle radius
rgap      = 0.4;    // knuckle clearance
spine     = 13;     // 45° hinge spine (legs of the triangle along Y and Z)
rod_d     = 4.3;    // M4 threaded rod
wire_bore = 13;     // hollow part of the hinge for the speaker + battery wires
channel_d = 7;      // hole from each block into the hinge
lip       = 11;     // inner plates stop this far short of the hinge edge
// knuckle segments along X (block B frame): B2 sits over the battery bay so the
// wire channel lands in the bay, not in the sealed chamber
seg_B1 = [8, 19.5];
seg_A1 = [24.5, 45];
seg_B2 = [45.3, 80];
seg_A2 = [80.3, 120];
seg_B3 = [120.3, 191.3];
teeth_n  = 24;      // detent clicks (360/24 = 15° steps)
teeth_h  = 1.0;
washer_t = 2.5;     // rosette washer body
spring_t = 1.5;     // M4 wave washer, compressed
key_r    = 5.5;     // washer key pins radius position
key_d    = 2.0;
knob_d   = 14;
knob_t   = 6;

// ---------------- Block A: screen block ----------------
wallA    = 2.5;
plateA_t = 3.0;
bezel_t  = 1.2;
scr_t    = 15.0;                 // glass + LCD + driver board, rear face flat - MEASURE
scr_win  = [154.56, 86.94];      // active area (official drawing)
scr_win_off = [0, 0];            // active area offset from glass centre [x, v] - MEASURE
scr_win_chamfer = 1.0;
scr_v0   = scr_margin;
// 4 printed clips hold the screen from behind (no screen hole pattern needed)
clip_v = [35, 95];
clip_t = 2.0;
clip_x = 3.4;                    // screw distance from the outer side face
clip_pilot_d = 1.7;              // M2 self-tapping

// Raspberry Pi 5 on the back plate, components facing the screen, USB/Ethernet
// end flush against the LEFT wall (ports reach into the wall cutouts), GPIO
// toward the hinge.  Stack from the plate: posts -> Pimoroni NVMe Base (SSD on
// its underside) -> Pi 5 -> Active Cooler -> 12 mm stacking header -> ReSpeaker.
pi_size  = [85, 56];
pi_port_over = 2.5;              // USB / RJ45 overhang past the PCB edge - MEASURE
pi_x0    = wallA + 0.3;          // PCB end 0.3 mm from the inner wall face
pi_v0    = 68;
pi_pcb_t = 1.6;
base_post_h = 7.0;               // plate to NVMe Base underside (2280 SSD + M.2 socket) - MEASURE
nvme_h   = 7.0;                  // NVMe Base underside to Pi PCB underside (PIM699) - MEASURE
base_pcb_t = 1.6;
ssd      = [80, 22, 4.0];        // M.2 2280 under the Base [x, v, h incl. socket] - MEASURE
pi_standoff = base_post_h + nvme_h;   // plate to Pi PCB underside
pi_parts_h = 3.0;                // low parts on the Pi (SoC, RAM, FPC sockets) - MEASURE
cooler   = [54, 40, 10.5];       // Active Cooler [x, v, height above the PCB] - MEASURE
cooler_x = 24;                   // cooler starts this far from the USB end - MEASURE
cooler_v = 6;                    // ... and this far from the non-GPIO edge - MEASURE
hat_gap  = 18;                   // Pi PCB top to HAT underside (cooler + 12 mm header) - MEASURE
hat_size = [65, 30];
hat_parts = [20, 12, 6];         // tallest HAT front parts (3.5 mm jack, JST) centred - MEASURE
header   = [51, 5];              // 2×20 GPIO header footprint [x, v]
pi_post_d= 6;
pi_pilot_d = 2.2;
// Pi 5 port cluster on the USB end: [v centre from the non-GPIO edge, width, height
// above the PCB top, depth into the board]
pi_ports = [[10.25, 16.0, 13.6, 21.5],     // RJ45      - MEASURE
            [29.1,  13.5, 16.0, 17.5],     // USB-A ×2  - MEASURE
            [47.0,  13.5, 16.0, 17.5]];    // USB-A ×2  - MEASURE
port_clear = 0.5;                // cutout clearance round each port
mic_d    = 2.5;
mic_spacing = 58.0;
mic_hole_v  = 129.5;             // pinholes in the top border
mic_chamfer = 0.8;
mic_tube_d  = 4.2;               // foam / silicone tube from HAT mic to pinhole

// Sony IMX219 camera behind the top border (2 screws, upper hole pair)
cam_pcb   = [25.0, 24.0];
cam_holes = [21.0, 12.5];
cam_lens_d = 8.4;
cam_lens_v = 140.5;
cam_lens_edge = 9.5;             // lens centre to the board edge nearest the hinge - MEASURE
cam_lens_h = 5.5;                // lens height above the PCB - MEASURE
cam_z     = 8.5;                 // PCB front face
cam_face_d = 12;                 // opening on the front face
cam_dx    = 4;                   // camera 4 mm right of centre, clear of the right mic tube

// HLK-LD2410C radar: pocket behind a thin plain-plastic window in the top border
radar_pocket = [22.5, 16.5, 5.0];   // [x, v, depth] internal pocket
radar_c   = [150, 138];          // pocket centre [x, v]
radar_face = 1.8;                // plastic left in front of the module (1.5 … 2.0)
radar_wall = 1.2;
radar_mod = [22, 16, 4.5];       // module stand-in - MEASURE

// right side (x = W): 4 buttons, EC11 encoder, USB-C and micro-HDMI pigtails
btn_d   = 12.2;                  // PBS-33B, 12 mm thread
btn_v   = [32, 52, 72, 92];      // [POWER, MUTE, MODE, AUX]  (20 mm pitch)
btn_z   = 30;
btn_labels = ["POWER", "MUTE", "MODE", "AUX"];
label_depth = 0.4;
label_size  = 2.6;
label_font  = "Liberation Sans:style=Bold";
enc_v = 116; enc_z = 30;         // EC11 shaft
enc_hole_d   = 7.2;
enc_knob_d   = 15;
enc_recess_d = 16.0;             // outer recess for the 15 mm knob
enc_recess_t = 1.0;
enc_body = [12.0, 12.5, 13.5];   // EC11 behind the panel [depth x, v, z] incl. pins - MEASURE
// panel-mount pigtail sockets: [v, z, cutout w (v), cutout h (z), screw pitch, body depth]
pt_usbc = [40, 47, 11.5, 6.5, 28, 30];    // USB-C female, gadget port - MEASURE
pt_hdmi = [80, 47, 13.0, 6.5, 28, 30];    // micro-HDMI female - MEASURE
pt_screw_d = 3.2;                          // M3 screw + nut inside

// left side (x = 0): Pi port cluster + DC-022K jack (well below the ports)
dc_jack_d   = 12.0;
dc_v = 30; dc_z = 36;

// boards on the back plate: [x0, v0, size x, size v, hole inset]
amp  = [110, 45, 30, 25, 2.5];
buck = [110, 10, 46, 27, 2.5];
board_post_h = 5;
buck_h = 14; amp_h = 12;

// ---------------- Block B: speaker chamber + battery bay ----------------
wallB    = 3.75;
lidB_t   = 3.75;
speaker_od     = 44.0;   // MEASURE
speaker_cutout = 38.0;
speaker_depth  = 26.0;
speaker_flange_t = 2.0;
spk_v    = 70;           // driver centre on the outer face
seat_depth  = 1.0;
gasket_w    = 1.5;
gasket_depth= 1.0;
grille_r    = 17;        // hole field radius (inside the cone)
grille_hole = 3.0;
grille_pitch= 4.2;
clamp_r     = 25.5;      // clamp-ring screw circle
// divider between the battery bay (x < div_x) and the sealed chamber
div_x  = 68;
div_t  = 2.5;
grommet = [135, 40, 4.0];        // speaker-wire hole in the divider [v, z, d] - seal with silicone
// 3×18650 side by side, axis along v
cell_d = 18.6; cell_l = 65.5;    // bare cells (BMS board does the protection) - MEASURE
cell_x = [14.25, 33.85, 53.45];
cell_v0 = 14;
cell_zc = wallB + cell_d / 2 + 0.5;
cradle_v = [cell_v0 + 8, cell_v0 + cell_l - 11];
cradle_t = 3; cradle_h = 7;
// IP2326 charger: USB-C on the left wall
ip_board = [23, 17, 1.6];        // [x, v, t] - MEASURE
ip_v0 = 88;
ip_pad = 4.0;                    // pads under the board
ip_usb = [7.4, 8.94, 3.26];      // receptacle [depth x, width v, height z]
ip_slot = [12.8, 6.8];           // outer slot for the plug overmould [v, z] - MEASURE
// 3S BMS / power-path board, taped to the bay floor
bms = [44, 86, 16, 45, 4];       // [x0, v0, size x, size v, height] - MEASURE
// KCD11 rocker on the left wall
rocker_v = 115; rocker_z = 30;
rocker_cut = [13.2, 8.8];        // [v, z] - MEASURE
rocker_bezel = [15.5, 10.5, 2.5];
rocker_depth = 15;               // body + tabs behind the panel - MEASURE
rocker_panel = 2.0;              // wall thinned to this round the rocker for the snap tabs

// ---------------- Shared details ----------------
foot_d = 10; foot_depth = 1.0;
magnet_d = 6.2; magnet_t = 2.2;           // 6×2 mm magnets keep it closed
magnets  = [[16, 16], [W - 16, 16]];          // [x, v] on both inner plates
bumper_w = 3; bumper_depth = 1.5;          // rubber strip on the foot edges (tent mode)

// ============================================================================
//  Derived
// ============================================================================
scr_x0 = scr_margin;
scr_cx = W / 2;
scr_cv = scr_v0 + scr_pcb[1] / 2;
scr_back_z = bezel_t + scr_t;
base_z1 = T - plateA_t - base_post_h;        // NVMe Base underside (rear)
pi_z1 = T - plateA_t - pi_standoff;          // Pi PCB underside (rear)
pi_top = pi_z1 - pi_pcb_t;                   // Pi component face (front)
hat_z = pi_top - hat_gap - 1.6;              // HAT front face
port_panel_z0 = pi_top - max([for (p = pi_ports) p[2]]) - port_clear - 2.5;   // left-wall notch / port panel bottom
// Pi 5 holes: 3.5 mm from the non-USB end (right), 58 x 49
pi_hole_pts = [for (x = [pi_x0 + pi_size[0] - 3.5, pi_x0 + pi_size[0] - 61.5], v = [pi_v0 + 3.5, pi_v0 + 52.5]) [x, v]];
hat_x0 = pi_x0 + pi_size[0] - hat_size[0];
hat_v0 = pi_v0 + pi_size[1] - hat_size[1];
mic_x  = [for (sx = [-1, 1]) hat_x0 + hat_size[0] / 2 + sx * mic_spacing / 2];
mic_pts  = [for (x = mic_x) [x, mic_hole_v]];                       // front face
mic_hat  = [for (x = mic_x) [x, hat_v0 + hat_size[1] / 2]];         // on the HAT - MEASURE
cam_x  = W / 2 + cam_dx;
cam_v0 = cam_lens_v + cam_lens_edge - cam_pcb[1];
cam_screws = [for (sx = [-1, 1]) [cam_x + sx * cam_holes[0] / 2, cam_lens_v]];
clip_pts = [for (x = [clip_x, W - clip_x], v = clip_v) [x, v]];
segs_A = [seg_A1, seg_A2];
segs_B = [seg_B1, seg_B2, seg_B3];
ip_z0 = wallB + ip_pad;                      // IP2326 board underside
ip_usb_c = [ip_v0 + ip_board[1] / 2, ip_z0 + ip_board[2] + ip_usb[2] / 2];   // receptacle centre [v, z]

// ============================================================================
//  Helpers
// ============================================================================
module rbox(size, r, inset = 0) {
    ri = max(r - inset, 0.05);
    s  = size - 2 * [inset, inset, inset];
    translate([inset, inset, inset])
        hull() for (x = [ri, s[0] - ri], y = [ri, s[1] - ri], z = [ri, s[2] - ri])
            translate([x, y, z]) sphere(r = ri, $fn = 24);
}
module xcyl(p, x0, x1, d) translate([x0, p[0], p[1]]) rotate([0, 90, 0]) cylinder(d = d, h = x1 - x0);  // p = [y, z]
module zcyl(p, z0, z1, d) translate([p[0], p[1], z0]) cylinder(d = d, h = z1 - z0);                    // p = [x, y]
module boxp(p0, p1) translate(p0) cube(p1 - p0);
// 2-D shape in the (Y, Z) plane extruded along X
module yz_extrude(x0, x1) translate([x0, 0, 0]) rotate([90, 0, 90]) linear_extrude(x1 - x0) children();
// rounded rectangle through a side wall (axis along X), centred on [v, z]
module xslot(c, w, h, x0, x1, r = 1) hull() for (dv = [-1, 1], dz = [-1, 1])
    xcyl([c[0] + dv * (w / 2 - r), c[1] + dz * (h / 2 - r)], x0, x1, 2 * r);
