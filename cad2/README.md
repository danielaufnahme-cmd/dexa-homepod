# FOLD speaker (v3 "soft" look, 7-inch) – two blocks on one hinge

Closed: one 203.3 × 155.2 × 124 mm block (2 × T = 62; + 9 mm hinge barrel at the back, + 13.8 mm hero knob on one side), screen on top. Open (30–90°): an A-frame tent standing on both foot edges.
All sizes are variables in `config.scad`. "Left" = x = 0 of the part frame (the Pi-port side), "right" = x = W (knob). Seen from the front, facing the screen, the port side is on your right.

- **Block A (screen):** Raspberry Pi Touch Display 2 (7", 189.32 × 120.24, 7 mm border, 28 mm top border), IMX219 camera (centred), HLK-LD2410C radar behind a 1.8 mm plain-plastic window in the top border, 2 mic pinholes.
  Pi stack on the inner plate: posts → Pimoroni NVMe Base (Raspberry Pi SSD 256 GB, M.2 2230, underneath) → Pi 5 → Active Cooler → 12 mm stacking header → ReSpeaker 2-Mic HAT.
  Left wall: Pi 5 USB-A ×4 + RJ45, in a port panel that is part of the plate. Below them: the DC-022K jack and the upright USB-C (gadget) + micro-HDMI pigtail sockets.
  Top (hinge) edge: POWER / MUTE / MODE / ACTION (PBS-33B). Right wall: EC11 under the hero knob.
  PAM8610 amp and buck sit on short posts beside the Pi. Vent slots on the foot and hinge edges.
- **Block B (speaker):** a divider wall splits it into:
  - a sealed chamber (right, x > 70.5) for the Echo Dot 3 driver, which fires through the hole field behind the printed grille panel;
  - a battery bay (left) for 3×18650 on printed cradles, a 3S BMS / power-path board, the IP2326 charger (USB-C slot in the left wall) and a KCD11 rocker (flush pocket).
- **Hinge:** M4 rod through 5 knuckles. A rosette washer and a wave washer give a click every 15°; the thumb knob locks any angle. The wires (speaker + battery power) run inside the hinge from B to A: a 7 mm hole in each block into a 13 mm hollow around the rod. In B the hole lands in the battery bay, so the chamber stays sealed; the speaker wires reach the bay through a 4 mm hole in the divider (seal it with silicone).

## v3 look (what changed from v2)
- **Soft body:** both blocks are one rounded shape (`soft_body()`): plan corners R10, outer-face edges an elliptic 7 × 14 mm round-over whose bed end is a 45° chamfer (prints face-down without supports), mating edges R1.5. Plates/lid follow the rounded corners. The side/foot screen border grew 5 → 7 mm to make room (W 199.3 → 203.3, L 153.2 → 155.2).
- **Colour (2026-12-11):** the whole case is black – every printed part in one black filament (shells, plate, lid, clips, grille panel, hero knob, lock knob, end cap, washer). No filament change: the old colour change at Z 3.2 (`face_split`) is gone; `face_split` stays only as the grille panel thickness and the render split of the screen shell.
- **Screen face:** plain window (no chamfer) = the active area 154.56 × 86.94 + 2 mm per side (`scr_win_m`), R3 corners, so only a 2 mm band of the black glass border shows (was 15.4 mm left/right, 14.7 mm top/bottom with the old 2 mm lip over the glass edge); camera centred with the two mic pinholes on one line (W/2 ± 29); radar hidden behind the face.
- **Speaker face:** the outer 3.2 mm of block B is a clip-in, fully printed black grille panel (no cloth, no glue): a honeycomb of 3099 hex pockets (2.4 mm across corners, 3.0 mm pitch, 0.92 mm webs, 48 % open) over the whole face inside a 3 mm plain rim. Outside the driver the pockets are blind (2.2 deep, 1.0 mm back skin; 1.2 deep over the 6 pegs); over the driver a 1 mm deep Ø46 plenum on the back makes the 188 holes inside it go through (703 mm² open; 486 mm² over the Ø36 tub hole field). Behind it the tub driver hole field: 37 × Ø4.4 hex = 465 mm² (v2: 55 × Ø3 = 322 mm²); the chamber stays sealed. 4 small black bumper dots (Ø6 × 1.6) on the panel are the feet when closed.
- **Controls:** the 4 PBS-33B buttons (POWER / MUTE / MODE / ACTION) moved to the top (hinge) edge of block A, flush in round pockets with small debossed icons (power, mic, three bars, star). The EC11 sits under a 32 mm hero knob on the right side; nothing else on that side.
- **Ports:** USB-C (gadget) and micro-HDMI pigtails moved to the left (port) side, upright, flange inside the wall in a slide-in channel (no outside screws); a tab on the plate holds them down. DC jack at v 54. Rocker sits flush in a pocket.
- **Hidden screws:** plate and lid screws are countersunk under 8 mm felt dots; no screw heads outside.
- **Hinge:** barrel-sized lock knob (fluted, closed end, nut inside) and a plain end cap on the right (captive nut) – no visible nut or rod end. Rubber-strip groove moved next to the inner foot corner (the real table contact in tent mode).
- **Vents:** unchanged positions, count and free area (owner: keep the cooling as is) – foot edge 20 × 14 mm², hinge edge 23 × 20 mm², plate field behind the Pi 11 slots; only restyled as round-ended slots.
- **Pi placement (owner question):** moving the Pi so its USB-C / micro-HDMI edge sits at an outer wall would put those plugs on the foot edge (into the table in tent mode) or the top/hinge edge (camera, buttons, hinge spine) – so the pigtails stay.

## Parts (`out3/stl/`) – print colour, orientation
| STL | Size (as exported) | Colour | Print |
|---|---|---|---|
| screen_shell | 203.3 × 164.2 × 71 | black (one filament, no change) | outer face down, no supports (45° edge chamfer, 45° hinge chin, 45° button boss, bridged side holes) |
| speaker_tub | 203.3 × 164.2 × 67.8 | black | outer face down, no supports |
| grille_panel | 197.6 × 149.6 × 5.6 | black | front down, pegs up, no supports (pocket roofs are 2 mm bridges); 0.4 nozzle, 0.2 layers, keep "detect thin walls" on for the 0.92 webs |
| screen_plate | 200.6 × 141.2 × 37.6 | black | as exported (outside face down); port panel and pigtail keeper tabs stand up |
| speaker_lid | 195.3 × 140 × 6.2 | black | as exported (outside face down) |
| hero_knob | Ø32 × 14 | black | back face down (nut/bushing recess bridged), rounded top up |
| knob, rod_cap | Ø17.4 × 7, Ø17.4 × 7 | black | closed outer end down, nut pocket up |
| washer | small | black | as exported |
| clamp_ring, screen_clip ×4 | small | black (inside) | as exported |

Everything fits the 220 × 220 bed of the Ender 3 V3 KE without splitting.

## Hardware
- M4 threaded rod cut to 197 mm (ends hidden in the knob and the end cap), 2× M4 nut (one in the knob, one in the end cap), M4 wave washer
- 10× M3×8 countersunk screws for the plate and lid (self-tapping into Ø2.5 pilots) + 10× Ø8 mm self-adhesive felt dots over the heads
- 3× M2.5 screws for the clamp ring. M2.5 screws for the NVMe Base posts and the amp/buck. M2.5 standoffs between the NVMe Base and the Pi (they come with the Base).
- 4× M2 screws for the screen clips, 2× M2 for the camera
- Pigtail sockets: no screws (slide-in channels); optional drop of hot glue
- PBS-33B ×4 with black caps; EC11 with a 15 mm D-shaft (or cut to length)
- 4× Ø6 × 1.6 mm black self-adhesive bumper dots (feet on the grille panel, in 0.6 mm seats)
- 2× foam or silicone tubes (~50 mm) from the HAT mics to the pinholes. They run between the HAT and the screen back, past the screen's top edge.
- 4× 6×2 mm magnets (keep it closed), a 3 × 3 mm rubber strip in each foot-edge groove (next to the inner foot corner)
- A foam gasket on the speaker seat. Seal the lid over the chamber and the divider top with thin closed-cell foam tape or silicone, and the divider wire hole with silicone.
- Velcro strap or foam to hold the cells in their cradles. Tape for the BMS.

## Assembly order (block A)
Fit the screen and clips. Fit the camera, radar (drop it into its pocket and add a dab of glue), buttons (from inside, head into the top-edge pocket), encoder (nut outside, then the hero knob), pigtails (slide the flange down into its channel) and DC jack. Fit the mic tubes into the pinhole collars. Build the NVMe Base + Pi + cooler + HAT stack on the plate, then lower the plate straight in: the ports slide into their panel, which fills the notch in the left wall.

## What changed in v2 (5" → 7") and why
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
- **Side parts:** radar module size, EC11 body, bushing and shaft length (`enc_bush`, `enc_shaft`), PBS-33B head size and body depth (`btn_cap`, `btn_body_l`), pigtail flange and plug overmould size (`pt_flange`, `pt_usbc`, `pt_hdmi`).
- **Block B:** driver OD, cell size (bare vs protected cells), IP2326 board / plug overmould slot, BMS size, KCD11 cutout and depth.

## Build
```
openscad -D 'part="speaker_tub"' -o ../out3/stl/speaker_tub.stl blocks.scad   # parts: see top of blocks.scad
openscad -D open=50 -o fold_50.png assembly.scad                              # open = 0 (closed) … 90
render/build.sh                                                               # photo renders -> render/out_v3/
```
Collision check: `openscad -D 'a="pi"' -D 'b="shell"' -o x.stl check.scad`. An empty result means no overlap. A zero-volume result means the faces only touch (a part seated on its post or ledge).
Names: screen pi nvme cooler header hat ports camera radar buck amp jack buttons encoder pigtails plugs tubes clips shell plate hero_knob · cells ip2326 bms rocker driver clamp tub lid panel · wire blockA blockB hinge_hw (use `-D open=…`) · skin12 (outer 1.2 mm of the body) outside (everything outside the body).
Note: run the checks on the live geometry; an imported STL of the shell fails in CGAL (OpenSCAD 2021) and the intersection then comes out empty, which looks like a pass.
