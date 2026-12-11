// ============================================================================
//  FOLD hinge: shared knuckle geometry (part frame of either block)
//
//  B1 | washer + spring | A1 | B2 | A2 | B3   on one M4 threaded rod.
//  B1 carries fixed rosette teeth; a toothed washer keyed to A1 is pushed onto
//  them by an M4 wave washer → 24 clicks (15°).  The thumb knob on the left
//  end clamps the whole stack to lock any angle.  B2 and the end of A2 are
//  hollow: the 2 speaker wires run along the rod from block B into block A.
// ============================================================================

// 45° spine (solid triangle behind the hinge) in the (Y, Z) plane
module spine2d() polygon([[L, T], [L - spine, T], [L, T - spine]]);

// teardrop knuckle: round about the axis, 45° chin toward the print bed
module knuckle2d() hull() { translate([L, T]) circle(r = rk); translate([L, T - rk * sqrt(2)]) circle(r = 0.01); }

module knuckles(segs) for (s = segs) yz_extrude(s[0], s[1]) knuckle2d();

// clear a cylinder round the axis everywhere except this block's own knuckles
module hinge_relief(own) difference() {
    xcyl([L, T], -1, W + 1, 2 * (rk + rgap));
    for (s = own) xcyl([L, T], s[0], s[1], 2 * (rk + rgap) + 1);
}

// rosette teeth on a face: zig-zag teeth rising along +Z from z = 0
module rosette(phase = 0) {
    a = 180 / teeth_n + 0.6; ri = rod_d / 2 + 0.3; ro = rk - 0.5;   // +0.6°: neighbours overlap, never just touch
    for (i = [0 : teeth_n - 1]) rotate([0, 0, phase + i * 360 / teeth_n])
        hull() polyhedron([[ri * cos(-a), ri * sin(-a), -0.3], [ro * cos(-a), ro * sin(-a), -0.3],
                    [ro * cos(a),  ro * sin(a),  -0.3], [ri * cos(a),  ri * sin(a),  -0.3],
                    [ri, 0, teeth_h], [ro, 0, teeth_h]],
                   [[0, 1, 2, 3], [0, 4, 5, 1], [2, 5, 4, 3], [1, 5, 2], [0, 3, 4]]);
}
// fixed teeth on the right face of B1, pointing +X
module b1_teeth() translate([seg_B1[1], L, T]) rotate([0, 90, 0]) rosette(0);

// toothed washer, keyed to two pins on A1 (part frame of block A)
module a1_keys() for (s = [-1, 1]) xcyl([L, T + s * key_r], seg_B1[1] + teeth_h + 0.5, seg_A1[0] + 0.01, key_d);

module rosette_washer() {
    x0 = seg_B1[1] + teeth_h;               // washer body starts at the teeth roots
    difference() {
        union() {
            xcyl([L, T], x0, x0 + washer_t, 2 * (rk - 0.2));
            translate([x0, L, T]) rotate([0, -90, 0]) rosette(180 / teeth_n);
        }
        xcyl([L, T], x0 - 2, x0 + washer_t + 1, rod_d + 0.2);
        for (s = [-1, 1]) xcyl([L, T + s * key_r], x0 - 2, x0 + washer_t + 1, key_d + 0.4);
    }
}

// thumb knob (lock) with a captive M4 nut, part frame of block B.  v3: barrel-sized,
// fine flutes, closed outer end; the nut sits in the inner face against B1.
module knob() difference() {
    x0 = seg_B1[0] - knob_t; x1 = seg_B1[0];
    union() {
        xcyl([L, T], x0 + 0.8, x1, knob_d);
        translate([x0, L, T]) rotate([0, 90, 0]) cylinder(d1 = knob_d - 1.6, d2 = knob_d, h = 0.81);   // soft end
    }
    for (i = [0 : 23]) translate([x0 - 1, L, T]) rotate([i * 15, 0, 0])
        translate([0, 0, knob_d / 2 + 0.25]) rotate([0, 90, 0]) cylinder(d = 1.3, h = knob_t + 2, $fn = 10);
    xcyl([L, T], x0 + knob_end, x1 + 1, rod_d);
    translate([x1 - 3.4, L, T]) rotate([0, 90, 0]) cylinder(d = 8.1, h = 3.41, $fn = 6);   // M4 nut
}
// plain end cap on the right end of the rod (captive M4 nut, closed outer end)
module rod_cap() difference() {
    x0 = seg_B3[1]; x1 = seg_B3[1] + cap_t;
    union() {
        xcyl([L, T], x0, x1 - 0.8, knob_d);
        translate([x1 - 0.81, L, T]) rotate([0, 90, 0]) cylinder(d1 = knob_d, d2 = knob_d - 1.6, h = 0.81);
    }
    xcyl([L, T], x0 - 1, x1 - knob_end, rod_d);
    translate([x0 - 0.01, L, T]) rotate([0, 90, 0]) cylinder(d = 8.1, h = 3.41, $fn = 6);
}
rod_x = [seg_B1[0] - knob_t + knob_end + 0.4, seg_B3[1] + cap_t - knob_end - 0.4];   // M4 rod ends

// holes common to the hinge of a block
module rod_hole(segs) for (s = segs) xcyl([L, T], s[0] - 1, s[1] + 1, rod_d);

// wire channel from the axis into the block interior, at x
module wire_channel(x) translate([x, L, T]) rotate([135, 0, 0]) cylinder(d = channel_d, h = 19, $fn = 32);
