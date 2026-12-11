// ============================================================================
//  Dexa HomePod v2 – "FOLD" two-block speaker  ·  SHARED PARAMETERS (mm)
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
scr_margin = 7.0;                // side + foot border (v3: 5 -> 7, room for the soft edge round the glass)
top_margin = 28.0;               // set by the 24 mm camera board above the glass (can't shrink): glass top + 0.25 tol + 0.5 + 24 board + 0.2..0.7 to the round-over hinge wall
W      = scr_pcb[0] + 2 * scr_margin;                 // 203.32  (must stay <= 204)
L      = scr_margin + scr_pcb[1] + top_margin;        // 155.24
T      = 62;       // block thickness (both blocks identical)

// ---------------- Soft body (v3 look) ----------------
// Outer edges: plan corners body_rc; the outer-face edges get an elliptic round-over
// face_a (in the face) x face_b (down the side), whose flat bed end turns into a
// 45 deg chamfer so it prints face-down without supports; mating (inner) edges inner_r.
body_rc = 10;
face_a  = 7;
face_b  = 14;
inner_r = 1.5;
face_split = 3.2;      // outer 3.2 mm of block B = grille panel; the screen shell is still split here for the renders (one filament, no colour change)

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
seg_B3 = [120.3, W - 8];
teeth_n  = 24;      // detent clicks (360/24 = 15° steps)
teeth_h  = 1.0;
washer_t = 2.5;     // rosette washer body
spring_t = 1.5;     // M4 wave washer, compressed
key_r    = 5.5;     // washer key pins radius position
key_d    = 2.0;
knob_d   = 2 * rk - 0.6;   // lock knob + right end cap: same diameter as the barrel
knob_t   = 7;            // knob from x = 1 to seg_B1[0]
knob_end = 1.6;          // closed outer end over the rod / nut (blind)
cap_t    = 7;            // right end cap length

// ---------------- Block A: screen block ----------------
wallA    = 2.5;
plateA_t = 3.0;
bezel_t  = 1.2;
scr_t    = 15.0;                 // glass + LCD + driver board, rear face flat - MEASURE
scr_win  = [154.56, 86.94];      // active area (official drawing)
scr_win_off = [0, 0];            // active area offset from glass centre [x, v] - MEASURE
// Window: the frame covers the black glass border up to scr_win_m beyond the active area on
// each side (2026-12-11, was a 2 mm lip over the glass edge = 15.4 / 14.7 mm of black glass showing).
// 2 mm keeps the pixels clear of the 1.2 mm bezel edge up to ~35 deg off-axis (pixels ~3 mm behind
// the bezel front) and leaves room for a small active-area offset; re-check after measuring scr_win_off.
scr_win_m = 2.0;
scr_win_r = 3.0;                 // window corner radius: the arc stays 1.6 mm clear of the active corners
scr_v0   = scr_margin;
// 4 printed clips hold the screen from behind (no screen hole pattern needed)
clip_v = [42, 100];
clip_t = 2.0;
clip_x = scr_margin - 1.6;       // screw distance from the outer side face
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
ssd      = [30, 22, 4.0];        // Raspberry Pi SSD 256 GB, M.2 2230, under the Base [x, v, h incl. socket] - MEASURE
                                 // (nothing in the case depends on the SSD length)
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
mic_chamfer = 0;                 // v3: plain pinholes
mic_tube_d  = 4.2;               // foam / silicone tube from HAT mic to pinhole

// Sony IMX219 camera behind the top border (2 screws, upper hole pair)
cam_pcb   = [25.0, 24.0];
cam_holes = [21.0, 12.5];
cam_lens_d = 8.4;
cam_lens_v = L - 12.74;          // lens 9.5 from the board edge, board end 3.2 from the hinge-edge skin
cam_lens_edge = 9.5;             // lens centre to the board edge nearest the hinge - MEASURE
cam_lens_h = 5.5;                // lens height above the PCB - MEASURE
cam_z     = 8.5;                 // PCB front face
cam_face_d = 10;                 // plain round opening on the front face (v3: no cone)
cam_dx    = 0;                   // v3: centred; the mics sit either side on the same line
mic_hole_v = cam_lens_v;         // mics on the camera line, centred on the face

// HLK-LD2410C radar: pocket behind a thin plain-plastic window in the top border
radar_pocket = [22.5, 16.5, 5.0];   // [x, v, depth] internal pocket
radar_c   = [W / 2 + 50, L - 15.24];   // pocket centre [x, v] (hidden behind the dark face)
radar_face = 1.8;                // plastic left in front of the module (1.5 … 2.0)
radar_wall = 1.2;
radar_mod = [22, 16, 4.5];       // module stand-in - MEASURE

// top edge (hinge face of block A, y = L): 4 PBS-33B buttons, flush in round pockets
btn_d   = 12.2;                  // PBS-33B, 12 mm thread
btn_pitch = 22;
btn_x   = [for (i = [0 : 3]) W / 2 + (i - 1.5) * btn_pitch];   // [POWER, MUTE, MODE, ACTION]
btn_z   = 39;                    // above the v2 hinge-edge vent band (z 20..30; pockets end 1.75 mm above it), 3 mm further from the barrel than v3 (finger room by the knuckles)
btn_cap = [13.5, 5.0];           // PBS-33B head above the panel [d, height] - MEASURE
btn_proud = 0.3;                 // head stands this much out of its pocket
btn_panel = 2.0;                 // panel thickness the PBS-33B nut clamps
btn_body_l = 24;                 // body + lugs behind the panel - MEASURE
icon_dx = 11;                    // debossed icon centre beside each button (between the pockets)
icon_scale = 0.8;
icon_depth = 0.4;
// right side (x = W): EC11 encoder under the big amber knob
enc_v = L - 34; enc_z = 34;      // EC11 shaft
enc_hole_d   = 7.2;
enc_recess_d = 33.6;             // shallow seat ring round the knob
enc_recess_t = 0.8;
enc_body = [12.0, 12.5, 13.5];   // EC11 behind the panel [depth x, v, z] incl. pins - MEASURE
enc_shaft = 15;                  // D-shaft length above the bushing face (buy 15 mm or cut) - MEASURE
hk_d   = 32;                     // hero knob
hk_h   = 14;
hk_gap = 0.6;                    // knob back face to the recess floor
enc_nut = [12.5, 2.6];           // M7 nut + washer clearance under the knob [d, h]
enc_bush = [7, 7];               // M7 bushing [d, length above the EC11 body] - MEASURE
// left side (x = 0): Pi port cluster, DC-022K jack and the two panel-mount pigtails.
// v3: the pigtails stand upright, flange INSIDE the wall in a printed slide-in channel
// (no outside screws); the plug overmould enters a plain slot.
// [v, z, body w (v), body h (z), body depth, plug slot w (v), plug slot h (z)]
pt_usbc = [19, 36, 6.5, 11.5, 30, 7.6, 13.2];   // USB-C female, gadget port - MEASURE
pt_hdmi = [31, 36, 6.5, 13.0, 30, 7.6, 13.6];   // micro-HDMI female - MEASURE
pt_flange = [10, 36, 1.2];                      // flange [w (v), h (z), t] - MEASURE
pt_lip = 1.2;                                   // channel lips over the flange edges

dc_jack_d   = 12.0;
dc_v = 54; dc_z = 34;

// boards on the back plate: [x0, v0, size x, size v, hole inset]
amp  = [110, 45, 30, 25, 2.5];
buck = [110, 10, 46, 27, 2.5];
board_post_h = 5;
buck_h = 14; amp_h = 12;

// ---------------- Block B: speaker chamber + battery bay ----------------
wallB    = 3.75;
lidB_t   = 3.75;
floorB   = face_split + wallB;   // v3: the outer 3.2 mm of block B is the printed grille panel; tub face at z = face_split
// printed grille panel (charcoal, no cloth): honeycomb perforation over the whole face,
// blind pockets everywhere except over the driver, where a 1 mm plenum on the back
// links the panel holes to the tub hole field.  Follows the body round-over.
fab_gap  = 0.3;                  // panel edge to the tub silhouette
grille_rim   = 3.0;              // solid flat band between the round-over and the holes
grille_fr    = 5.0;              // corner radius of the hole field
grille_hd    = 2.4;              // hex hole across corners (2.08 across flats)
grille_hp    = 3.0;              // hex grid pitch -> 0.92 mm webs, 48 % open
grille_blind = 2.2;              // pocket depth outside the driver zone (1.0 mm back skin)
grille_shallow = 1.2;            // pockets over the pegs (peg root stays solid)
plenum_r = 23; plenum_t = 1.0;   // back recess over the driver: panel holes inside it go through
peg_d = 3.6; peg_l = 2.4;        // press-fit pegs on the panel back
peg_pts = [[30, 14], [W - 30, 14], [30, L - 30], [W - 30, L - 30], [W / 2, 14], [W / 2, L - 30]];
foot_pts = [[22, 22], [W - 22, 22], [22, L - 26], [W - 22, L - 26]];   // rubber dots (feet when closed)
dot_d = 6; dot_h = 1.6; dot_depth = 0.6;   // 6 x 1.6 mm black bumper dots, 1.0 proud
speaker_od     = 44.0;   // MEASURE
speaker_cutout = 38.0;
speaker_depth  = 26.0;
speaker_flange_t = 2.0;
spk_v    = 70;           // driver centre on the outer face
seat_depth  = 1.0;
gasket_w    = 1.5;
gasket_depth= 1.0;
grille_r    = 18;        // tub hole field radius (inside the cone), behind the panel plenum
grille_hole = 4.4;
grille_pitch= 5.0;
clamp_r     = 25.5;      // clamp-ring screw circle
// divider between the battery bay (x < div_x) and the sealed chamber
div_x  = 68;
div_t  = 2.5;
grommet = [135, 40, 4.0];        // speaker-wire hole in the divider [v, z, d] - seal with silicone
// 3×18650 side by side, axis along v
cell_d = 18.6; cell_l = 65.5;    // bare cells (BMS board does the protection) - MEASURE
cell_x = [14.25, 33.85, 53.45];
cell_v0 = 17;                    // v3: clear of the rounded corner + its pillar
cell_zc = floorB + cell_d / 2 + 0.5;
cradle_v = [cell_v0 + 8, cell_v0 + cell_l - 11];
cradle_t = 3; cradle_h = 7;
// IP2326 charger: USB-C on the left wall
ip_board = [23, 17, 1.6];        // [x, v, t] - MEASURE
ip_v0 = 88;
ip_pad = 7.0;                    // pads under the board (v3: slot clear of the round-over)
ip_usb = [7.4, 8.94, 3.26];      // receptacle [depth x, width v, height z]
ip_slot = [12.8, 6.8];           // outer slot for the plug overmould [v, z] - MEASURE
// 3S BMS / power-path board, taped to the bay floor
bms = [44, 86, 16, 45, 4];       // [x0, v0, size x, size v, height] - MEASURE
// KCD11 rocker on the left wall
rocker_v = 115; rocker_z = 30;
rocker_cut = [13.2, 8.8];        // [v, z] - MEASURE
rocker_bezel = [15.5, 10.5, 2.5];
rocker_depth = 15;               // body + tabs behind the panel - MEASURE
rocker_panel = 2.0;              // panel left behind the flush pocket for the snap tabs
rocker_recess = 2.7;             // v3: bezel sits flush in a pocket

// ---------------- Shared details ----------------
magnet_d = 6.2; magnet_t = 2.2;           // 6×2 mm magnets keep it closed
magnets  = [[16, 16], [W - 16, 16]];          // [x, v] on both inner plates
bumper_w = 3; bumper_depth = 1.5;          // rubber strip on the foot edges (tent mode)
screw_cap = [8.4, 1.0];                    // recess over each plate / lid screw head for an 8 mm felt dot
// vents: SAME positions, count and free area as v2 (owner: keep the cooling as it is);
// v3 only restyles them as round-ended slots of the same area, centred on the block.
// [count, pitch, slot w, slot length, z0, z1]
vent_foot  = [20, 7, 2.0, 5.43 + 2.0, 26, 33];    // foot edge of block A: 20 x 14 mm2 = 280 mm2
vent_hinge = [23, 7, 2.0, 8.43 + 2.0, 20, 30];    // hinge edge of block A: 23 x 20 mm2 = 460 mm2
vent_hinge_depth = 9;                              // cut depth from the hinge face (as v2)
vent_fields = [[pi_x0 + 12, pi_x0 + 72, pi_v0 + 8, pi_v0 + 48]];   // screen plate, behind the Pi (as v2)
vent_pitch = 6;

// ============================================================================
//  Derived
// ============================================================================
scr_x0 = scr_margin;
scr_top = scr_v0 + scr_pcb[1];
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
mic_x  = [for (sx = [-1, 1]) W / 2 + sx * mic_spacing / 2];                  // v3: centred on the face
mic_pts  = [for (x = mic_x) [x, mic_hole_v]];                       // front face
mic_hat  = [for (sx = [-1, 1]) [hat_x0 + hat_size[0] / 2 + sx * mic_spacing / 2, hat_v0 + hat_size[1] / 2]];   // on the HAT - MEASURE
cam_x  = W / 2 + cam_dx;
cam_v0 = cam_lens_v + cam_lens_edge - cam_pcb[1];
cam_screws = [for (sx = [-1, 1]) [cam_x + sx * cam_holes[0] / 2, cam_lens_v]];
clip_pts = [for (x = [clip_x, W - clip_x], v = clip_v) [x, v]];
segs_A = [seg_A1, seg_A2];
segs_B = [seg_B1, seg_B2, seg_B3];
ip_z0 = floorB + ip_pad;                      // IP2326 board underside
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

// ---------------- v3 soft body ----------------
// Round-over of the outer-face edge: inset of the skin from the side plane at depth z.
// Ellipse face_a x face_b, its flat end near the bed replaced by the 45 deg tangent (printable).
fu_t = face_b / sqrt(face_a * face_a + face_b * face_b);
fz_t = face_b * (1 - fu_t);                          // chamfer / ellipse tangent height
fx_t = face_a * (1 - sqrt(1 - fu_t * fu_t));
face_inset0 = fx_t + fz_t;                           // skin inset at z = 0 (edge of the flat face)
function skin_in(z) = z <= fz_t ? face_inset0 - z
    : z >= face_b ? 0 : face_a * (1 - sqrt(1 - pow((face_b - z) / face_b, 2)));
// (r, z) profile of one plan corner (r from the corner centre), full height T
function soft_prof(n = 24) = concat(
    [[0, 0]],
    [for (i = [0 : n]) let(z = face_b * i / n) [body_rc - skin_in(z), z]],
    [for (i = [0 : 8]) let(a = 90 * i / 8) [body_rc - inner_r + inner_r * cos(a), T - inner_r + inner_r * sin(a)]],
    [[0, T]]);
corner_c = [[body_rc, body_rc], [W - body_rc, body_rc], [body_rc, L - body_rc], [W - body_rc, L - body_rc]];
// the outer body of a block (inset > 0: the same body shrunk, e.g. for the inner cavity)
module soft_body(inset = 0) hull() for (c = corner_c)
    translate([c[0], c[1], 0]) rotate_extrude($fn = 64) offset(delta = -inset) polygon(soft_prof());
// plan outline of the body inset by d (rounded rectangle)
module rr2d(d) hull() for (c = corner_c) translate(c) circle(r = max(body_rc - d, 0.1), $fn = 48);
// plan outline of the body at depth z (on the round-over), inset by a further d
module skin2d(z, d = 0) rr2d(skin_in(z) + d);
// solid round-over slab between z0 and z1, shrunk by d all round (hull of two outlines)
module skin_slab(z0, z1, d = 0) hull() {
    translate([0, 0, z0]) linear_extrude(0.01) skin2d(z0, d);
    for (i = [1 : 8]) let(z = z0 + (z1 - z0) * i / 8) translate([0, 0, z - 0.01]) linear_extrude(0.01) skin2d(z, d);
}
