# FOLD speaker (v2, 7-inch) – two blocks on one hinge

Closed: one 199.3 × 153.2 × 124 mm block (2 × T = 62), screen on top. Open (30–90°): an A-frame tent standing on both foot edges.
All sizes are variables in `config.scad`. "Left" = x = 0 of the part frame (the Pi-port side), "right" = x = W (buttons). Seen from the front, facing the screen, the port side is on your right.

- **Block A (screen):** Raspberry Pi Touch Display 2 (7", 189.32 × 120.24, 5 mm border, 28 mm top border), IMX219 camera (4 mm right of centre), HLK-LD2410C radar behind a 1.8 mm plain-plastic window in the top border, 2 mic pinholes.
  Pi stack on the inner plate: posts → Pimoroni NVMe Base (2280 SSD underneath) → Pi 5 → Active Cooler → 12 mm stacking header → ReSpeaker 2-Mic HAT.
  Left wall: Pi 5 USB-A ×4 + RJ45, in a port panel that is part of the plate. Below them is the DC-022K jack.
  Right wall: POWER / MUTE / MODE / AUX (PBS-33B), EC11 encoder with a knob recess, panel-mount USB-C (gadget) and micro-HDMI pigtail sockets.
  PAM8610 amp and buck sit on short posts beside the Pi. Vent slots on the foot and hinge edges.
- **Block B (speaker):** a divider wall splits it into:
  - a sealed chamber (right, x > 70.5) for the Echo Dot 3 driver, which fires through the grille;
  - a battery bay (left) for 3×18650 on printed cradles, a 3S BMS / power-path board, the IP2326 charger (USB-C slot in the left wall) and a KCD11 rocker.
- **Hinge:** M4 rod through 5 knuckles. A rosette washer and a wave washer give a click every 15°; the thumb knob locks any angle. The wires (speaker + battery power) run inside the hinge from B to A: a 7 mm hole in each block into a 13 mm hollow around the rod. In B the hole lands in the battery bay, so the chamber stays sealed; the speaker wires reach the bay through a 4 mm hole in the divider (seal it with silicone).

## Parts (`out2/stl/`)
| STL | Size (print orientation) | Print |
|---|---|---|
| screen_shell | 199.3 × 162.2 × 71 | outer face down, no supports (45° hinge chin, bridged side holes) |
| speaker_tub | 199.3 × 162.2 × 71 | outer face down, no supports |
| screen_plate | 196.6 × 139.2 × 37.6 | as exported (outside face down); the port panel stands up as a wall, port holes are bridged |
| speaker_lid | 191.3 × 138 × 6.2 | as exported (outside face down) |
| clamp_ring, washer, knob | small | as exported |
| screen_clip | small | as exported, print 4 |

Everything fits the 220 × 220 bed of the Ender 3 V3 KE without splitting.

## Hardware
- M4 threaded rod ~195 mm, M4 nut (in the knob), M4 nut (right end), M4 wave washer
- 10× M3×8 screws for the plate and lid (self-tapping into Ø2.5 pilots)
- 3× M2.5 screws for the clamp ring. M2.5 screws for the NVMe Base posts and the amp/buck. M2.5 standoffs between the NVMe Base and the Pi (they come with the Base).
- 4× M2 screws for the screen clips, 2× M2 for the camera
- 4× M3 screws + nuts for the two pigtail sockets
- 2× foam or silicone tubes (~45 mm) from the HAT mics to the pinholes. They run between the HAT and the screen back, past the screen's top edge.
- 4× 6×2 mm magnets (keep it closed), stick-on feet, a rubber strip in the foot-edge grooves
- A foam gasket on the speaker seat. Seal the lid over the chamber and the divider top with thin closed-cell foam tape or silicone, and the divider wire hole with silicone.
- Velcro strap or foam to hold the cells in their cradles. Tape for the BMS.

## Assembly order (block A)
Fit the screen and clips. Fit the camera, radar (drop it into its pocket and add a dab of glue), buttons, encoder, pigtails and DC jack. Fit the mic tubes into the pinhole collars. Build the NVMe Base + Pi + cooler + HAT stack on the plate, then lower the plate straight in: the ports slide into their panel, which fills the notch in the left wall.

## What changed (5" → 7") and why
- The face grew to 199.3 × 153.2 for the Touch Display 2 (under the 204 mm width limit). The top border grew to 28 mm so the camera, the radar and the mic holes all fit in front of the screen's top edge.
- T went from 44 to 62. The Pi stack, from the plate: 7 mm SSD space, 7 mm NVMe Base, Pi, then 18 mm (Active Cooler + stacking header) to the HAT. The HAT's tall parts need ~6.5 mm clear of the 15 mm screen.
- The Pi moved flush against the left wall so its ports reach into clean cutouts and plugs seat fully. The cutouts are in a port panel on the plate, because the Pi can only go in with the plate. The DC jack moved below the ports (v 30, z 36).
- Right side: a 4th button (AUX), the EC11 encoder and two pigtail sockets.
- Radar: a pocket in the top border, at a distance from the camera, screws and the screen's metal back. Only 1.8 mm of plain plastic is in front of it.
- The hinge segments shifted (B2 = 45.3…80) so the wire hole in B opens into the battery bay, not the sealed chamber.
- Amp and buck moved beside the Pi on 5 mm posts. The plugs no longer pass under them.
- Pillars, clips, vents and the lid ribs moved to clear the new parts.

## Measure before printing
Every value marked `MEASURE` in `config.scad`:
- **Screen:** thickness `scr_t`, active-area offset `scr_win_off`.
- **Pi 5:** port overhang `pi_port_over`, port positions and sizes `pi_ports`, low-part height.
- **Stack:** NVMe Base heights (`base_post_h`, `nvme_h`, `ssd`), Active Cooler size, `hat_gap`, HAT tall parts, HAT mic position.
- **Camera:** lens edge and height.
- **Side parts:** radar module size, EC11 body, pigtail socket cutouts and screw pitch.
- **Block B:** driver OD, cell size (bare vs protected cells), IP2326 board / plug overmould slot, BMS size, KCD11 cutout and depth.

## Build
```
openscad -D 'part="speaker_tub"' -o ../out2/stl/speaker_tub.stl blocks.scad   # parts: see top of blocks.scad
openscad -D open=50 -o ../out2/fold_50.png assembly.scad                     # open = 0 (closed) … 90
```
Collision check: `openscad -D 'a="pi"' -D 'b="shell"' -o x.stl check.scad`. An empty result means no overlap. A zero-volume result means the faces only touch (a part seated on its post or ledge).
Names: screen pi nvme cooler header hat ports camera radar buck amp jack buttons encoder pigtails plugs tubes clips shell plate · cells ip2326 bms rocker driver clamp tub lid · wire blockA blockB (use `-D open=…`).
