# Dexa HomePod: Parts List

The final parts list after the cost review. Prices are estimates delivered to Spain; check them before ordering.
Item numbers, links and dimensions are in [PARTS_AND_DIMENSIONS.md](PARTS_AND_DIMENSIONS.md). It still lists the 512 GB SSD, which this list replaces.

**Total: about €331–341.** That is about €326 of electronics plus about €5–15 of case hardware.

## Changes from the original plan

| Change | Effect |
|---|---|
| Lexar NM620 512 GB (€82.99) replaced by the official Raspberry Pi SSD 256 GB (M.2 2230) | about −€51; 256 GB is enough (about 130 GB stays free) |
| AUX cable dropped | −€2.24; the 4th button becomes the user-assignable Action button |
| Panel cables (USB-C + micro-HDMI) kept | the Pi's port edge cannot reach an outer wall cleanly in the case |
| v3 case ("soft and homey") | adds felt and rubber dots and light button caps; the speaker grille is printed (no fabric or glue, −€15) |

## RaspiPC.es (about €205)

| # | Part | Price |
|---|---|---|
| 1 | Raspberry Pi 5, 4 GB | €102.20 |
| 2 | Official Raspberry Pi Touch Display 2, 7" 1280×720 DSI | ~€57.65 |
| 3 | Official Raspberry Pi SSD 256 GB, M.2 2230 | ~€30–35 |
| 4 | 40-pin 12 mm stacking GPIO header | €2.66 |
| 5 | Pi 5 RTC backup battery (ML2020, 2-pin JST) | ~€4.50 |
| | Shipping (GLS) | ~€6.00 |

## Amazon.es (about €34, free shipping)

| # | Part | Price |
|---|---|---|
| 6 | Pimoroni NVMe Base (PIM699) | €24.49 |
| 7 | Official Raspberry Pi 5 Active Cooler | €9.99 |

## NKON.nl (about €16)

| # | Part | Price |
|---|---|---|
| 8 | 3× Samsung INR18650-35E, 3400 mAh, genuine | €7.77 |
| | Shipping | ~€8.23 |

## AliExpress Choice (about €71)

**Sound, camera, sensors, controls**

| # | Part | Price |
|---|---|---|
| 9 | Sony IMX219 8 MP camera, 77° lens, 22-pin Pi 5 cable | €9.99 |
| 10 | Keyestudio ReSpeaker 2-Mic Pi HAT (WM8960) | €9.79 |
| 11 | PAM8610 12 V 2×15 W amplifier board | €3.69 |
| 12 | HLK-LD2410C 24 GHz mmWave presence radar | ~€3.50 |
| 13 | EC11 rotary encoder, **15 mm D-shaft** | ~€2.00 |
| 14 | PBS-33B 12 mm momentary buttons (5 pcs; 4 used: Power, Mute, Mode, Action) | €3.19 |

**Power**

| # | Part | Price |
|---|---|---|
| 15 | 12 V 5 A EU wall adapter (5.5×2.1 mm) | ~€7.50 |
| 16 | 12 V → 5 V **5 A** USB-C buck converter | ~€5.00 |
| 17 | DC-022K 5.5×2.1 mm panel jack (2 pcs, pre-wired) | €3.99 |
| 18 | Panel-mount pigtails: USB-C + micro-HDMI, 10–15 cm | ~€5.00 |

**Battery and power path**

| # | Part | Price |
|---|---|---|
| 19 | 3S 18650 holder | ~€2.00 |
| 20 | IP2326 3S 12.6 V USB-C charger | ~€3.00 |
| 21 | 3S 20 A balanced BMS | ~€2.00 |
| 22 | INA219 voltage / current sensor (battery meter) | ~€2.50 |
| 23 | KCD11 mini rocker switch | ~€1.50 |
| 24 | D4184 (or LR7843) MOSFET switch module | ~€1.00 |
| 25 | FQP27P06 P-MOSFET + 10SQ045 Schottky diodes + 10 kΩ resistor | ~€3.50 |
| 26 | Mini 12 V → 5 V 3 A buck (for the charger) | ~€1.50 |

## Case (v3) hardware (about €5–15)

| Part | Price |
|---|---|
| 4× Ø6×1.6 mm black bumper dots (feet when closed) | ~€2 |
| 10× Ø8 mm felt dots (cover the screws) | ~€2 |
| Cream / white caps for the PBS-33B buttons | ~€1 |
| M4 threaded rod ~197 mm, 2× M4 nut, M4 wave washer | ~€3 |
| 10× M3×8 countersunk screws (plate and lid) | ~€1 |
| M2 / M2.5 screws, 4× 6×2 mm magnets, stick-on feet, foam tape | ~€3–5 |
| 2× foam / silicone tubes ~45 mm (HAT mics to the pinholes), Velcro strap for the cells | ~€2 |

## Already owned (€0)

- Echo Dot 3rd Gen (C78MP8) 1.6" 4 Ω speaker
- Samsung PRO 128 GB microSD card (first boot and backup)
- Dupont wires
- PLA / PETG filament: sand, charcoal and amber (knob)

## Considered and not taken

| Option | Saving | Why not |
|---|---|---|
| microSD instead of SSD | ~€25 | Slower boot and apps (about 25 s vs 12 s to the clock), shorter life |
| Passive heatsink | ~€7 | The Pi slows down under load in a closed case |
| USB microphone instead of the ReSpeaker | ~€5–7 | Worse voice pickup, no hardware mute |
| OV5647 camera instead of the IMX219 | ~€4 | Worse in dim light; Face ID fails more |
| Pi 5 2 GB | ~€35–40 | The 3B offline AI model does not fit |
| Cheaper 1024×600 screen | ~€20 | Blurrier; the UI is designed for 1280×720 |
| No battery | ~€35 | No Carry mode; a power cut reboots the device |
