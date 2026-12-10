# Prompt to Modify `cad2/` (FOLD v2 OpenSCAD Enclosure) — 5.0" Screen + Raspberry Pi 5 (4 GB) + IMX219 Camera

Copy and paste the prompt below into your 3D CAD CLI inside `/home/daniel/Projects/dexa_homepot`:

---

```markdown
Modify the existing two-block hinged OpenSCAD design in `cad2/` (`config.scad`, `blocks.scad`, `hinge.scad`, `assembly.scad`) to upgrade it from the 3.5" SPI screen + Pi Zero 2 W to a **5.0" Slim HDMI IPS Capacitive Touchscreen + Raspberry Pi 5 (4 GB) + Sony IMX219 8 MP CSI Camera**, while keeping the exact FOLD v2 two-block hinged aesthetic and airtight speaker chamber.

### 1. Screen-First Front Face Sizing (CRITICAL REQUIREMENT)
- **Screen:** 5.0" Slim HDMI IPS Capacitive Touchscreen (800×480, HDMI + USB touch).
  - Parameterize exact screen dimensions in `config.scad`:
    - `scr_pcb = [121.0, 76.0];` (outer glass/PCB size — mark `MEASURE` for final caliper check)
    - `scr_win = [108.0, 65.0];` (visible active display area — mark `MEASURE`)
    - `scr_t = 9.0;` (total glass + driver PCB thickness including rear connectors)
    - `scr_margin = 5.0;` (**EXACTLY 5.0 mm border on all 4 sides** holding the screen!)
- **Block Outer Footprint (Derived Automatically from Screen + 5 mm Margin):**
  - Set `W = scr_pcb[0] + 2 * scr_margin;` (≈ **131.0 mm**)
  - Set `L = scr_pcb[1] + 2 * scr_margin;` (≈ **86.0 mm**)
  - Center the screen symmetrically on Block A's outer face so all 4 borders are **evenly 5.0 mm** wide (`scr_x0 = scr_margin`, `scr_v0 = scr_margin`).
  - Keep Block B's outer `W × L` identical to Block A so when folded closed (`open = 0`) both blocks form one clean, flush rectangular brick.
- **HDMI & USB Touch Cable Clearance:**
  - Leave internal clearance behind/beside the 5.0" driver PCB for a **short flat Micro-HDMI-to-HDMI ribbon cable** and the **USB touch cable** looping cleanly to the Raspberry Pi 5's Micro-HDMI and USB-A ports.

### 2. Upgrade Compute Bay: Raspberry Pi 5 (4 GB) + Keyestudio ReSpeaker 2-Mic Pi HAT V1.0
- Replace the Pi Zero 2 W mount (`65 × 30 mm`) in Block A with **Raspberry Pi 5 (4 GB)** parameters:
  - `pi_size = [85.0, 56.0];`
  - `pi_holes = [58.0, 49.0];` (4× M2.5 mounting standoffs)
  - `pi_stack_h = 26.0;` (Pi 5 + Keyestudio ReSpeaker 2-Mic Pi HAT V1.0 stacked, plus low-profile thermal heatsink clearance)
  - Increase Block A thickness `T` (e.g., from `35 mm` to `40–44 mm` if needed — keep Block A and Block B equal thickness or adjust cleanly) so the 5.0" screen (`~9 mm`) + Pi 5 + ReSpeaker HAT (`~26 mm`) + rear plate (`3 mm`) stack comfortably with zero interference!
- **Microphone Pinholes:**
  - Keep the two **2.5 mm chamfered pinhole openings** (`mic_spacing = 58.0 mm`) aligned with the ReSpeaker 2-Mic Pi HAT's 2 onboard mics (routed to the top/hinge-side rim or front bezel rim with foam acoustic rings so they aren't blocked by the 5.0" screen).
- **Thermal Ventilation (Pi 5 Runs Warmer Than Pi Zero):**
  - Add clean, discrete ventilation slots along the top/bottom edges of **Block A ONLY** (never perforate Block B's airtight speaker chamber!).

### 3. Add Sony IMX219 8 MP CSI Camera (77° Lens, 22-Pin Ribbon)
- Add a clean camera mount in **Block A**:
  - `cam_pcb = [25.0, 24.0];`
  - `cam_holes = [21.0, 12.5];` (4× M2 mounting bosses)
  - `cam_lens_d = 8.4;` (centered lens cutout — position neatly in the top edge/bezel or side-top rim facing forward toward the user, clear of the 5.0" screen glass!)
  - Include a shallow internal slot for the **22-pin CSI flat ribbon cable** running straight into the Pi 5's CAM/DISP0 port.
  - Optional bonus: add a small 1.5 mm recessed groove for a tiny 3D-printed slide-over privacy shutter.

### 4. Updated Power, Audio & Side Controls in Block A
- **PAM8610 12 V Amp Board (`30 × 25 × 12 mm`):** Mount on Block A's inner plate near the ReSpeaker 3.5 mm jack (for the 10 cm 90° AUX cable) and near the hinge wire bore (`wire_bore = 8 mm`) feeding the 2 speaker wires into Block B.
- **12 V → 5 V 3 A USB-C Buck Converter (`46 × 27 × 14 mm`):** Mount on Block A's inner plate with clearance for its USB-C plug into the Pi 5's USB-C power port.
- **Right Side Panel Buttons:** Keep the **12.2 mm** cutouts for **PBS-33B 12 mm momentary push buttons** (`POWER` and `MUTE`, plus optional `MODE` if it fits cleanly within `L = 86 mm`) with 24 mm internal depth clearance.
- **Left Side / Rear Panel DC Power Input:** Keep the **12.0 mm** cutout (`dc_jack_d = 12.0`) for the **DC-022K 5.5×2.1 mm** panel-mount female jack.

### 5. Block B — Split Sealed Speaker Chamber + Portable 3×18650 Battery Bay (Echo Dot 3rd Gen `C78MP8`)
- Scale Block B to match Block A's exact `W × L × T` (`131.0 × 86.0 × 42.0 mm`) so both blocks form a symmetrical, flush brick when folded closed (`131 × 86 × 84 mm` total closed — **0 mm wider or taller** than the 5.0" screen build!).
- Split Block B's internal cavity (`~123.5 × 78.5 × 34.5 mm`) with a **3.75 mm airtight vertical divider wall** into two completely isolated compartments:
  1. **Left Compartment — Sealed Acoustic Speaker Chamber (`~58 × 78.5 × 34.5 mm` ≈ 157 mL):**
     - Completely airtight chamber for the salvaged **Echo Dot 3rd Gen 1.6" 4 Ω driver** (`speaker_od = 44.0`, `speaker_cutout = 38.0`, `speaker_depth = 26.0`, `wallB = 3.75 mm`).
     - Keep the sealed gasket groove, clamp ring, and single **3.5 mm** speaker-wire pass-through hole (to seal with silicone).
  2. **Right Compartment — Portable Battery & Power Bay (`~62 × 78.5 × 34.5 mm`):**
     - Houses a **3S1P 3×18650 Li-ion battery holder/pack** (`bat_size = [68.0, 58.0, 21.0]`, oriented lengthwise along the 78.5 mm axis with 1.5 mm foam pad clearance).
     - Mounting pockets/standoffs for the **3S Li-ion BMS + 12.6 V USB-C PD charging/power-path PCB** (`~42 × 22 × 10 mm`, with an external USB-C charging cutout on Block B's rear/side edge) and an **INA219 I2C voltage/current sensor** (`~25 × 22 × 6 mm`) for live battery % and clean 2% auto-shutdown.
     - Small cutout on Block B's rear/side edge for a **mini master power kill switch** (cuts amp/buck idle draw to 0.00 W when stored for travel).
     - Removable screwed battery access cover on Block B's inner plate (separate from the sealed speaker lid so you can service/replace cells without breaking the speaker seal!).
- **Hinge Wire Routing (`hinge.scad`):**
  - Keep the 15°-click rosette hinge + thumb lock knob scaled proportionally across `W = 131 mm`, and widen `wire_bore` to **9–10 mm** so the 2 speaker wires + 2 battery power wires (12 V/GND) + 2 thin I2C wires (SDA/SCL for INA219) pass cleanly from Block B to Block A without pinching.

### Verification
- Update `cad2/config.scad`, `cad2/blocks.scad`, `cad2/hinge.scad`, and `cad2/assembly.scad`.
- Re-render all STLs and preview PNGs (`open=0` closed and `open=50` tilted) into `out2/` and confirm zero component collisions in cross-section view, plus confirm the speaker chamber remains 100% airtight from the battery bay.
```
