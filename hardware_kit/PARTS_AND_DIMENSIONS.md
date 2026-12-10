# Dexa Homepot — Complete Hardware Kit, Links, Costs & Dimensions

All components for the **Raspberry Pi 5 (4 GB) + Official 7" Raspberry Pi Touch Display 2 (`1280×720` DSI) + Pimoroni NVMe Base (512 GB SSD) + Sony IMX219 8 MP Camera + Echo Dot 3rd Gen Speaker** build, with exact links, delivered EUR prices (Spain), physical dimensions for CAD (`Creality Ender 3 V3 KE` `220×220 mm` bed), and reference images in [`images/`](./images/).

---

## Total Cost Summary (Delivered to Spain)
| Store | Items | Est. Total |
| :--- | :--- | :---: |
| **RaspiPC.es** | Raspberry Pi 5 (4 GB, €102.20) + Official 7" Touch Display 2 (~€57.65) + 40-Pin 12 mm GPIO Header (€2.66) + Pi 5 RTC Battery (~€4.50) + ~€6.00 GLS shipping | **~€173.01** |
| **Amazon.es** | Pimoroni NVMe Base (`PIM699`, €24.49) + Lexar NM620 512 GB M.2 2280 (€82.99, *or PNY 500 GB €74.99*) + Official Pi 5 Active Cooler (€9.99) — FREE shipping | **€117.47** *(€109.47 w/ PNY)* |
| **NKON.nl** *(fast EU shipping!)* | 3× Samsung INR18650-35E (3400 mAh, €2.59 ea = €7.77 + ~€8.23 EU shipping) | **~€16.00** |
| **AliExpress Choice** | Camera, ReSpeaker HAT, PAM8610 amp, `12V→5V 5A` buck, `12V 5A` EU PSU, DC jack, 5× buttons (4 used), AUX cable, Battery & Power-Path Bypass kit (~€17.00), EC11 Knob, LD2410C Radar, USB-C + Micro-HDMI exterior pigtails (~€5.00) | **~€73.39** |
| **Already Owned** | Echo Dot 3rd Gen (`C78MP8`) Speaker, Samsung PRO 128 GB MicroSD Card, Dupont Wires, PLA/PETG Filament | **€0.00** |
| **Grand Total (Delivered to Spain)** | | **~€371.87 – €379.87** |

> *Note: Plus ~€5–€10 local hardware (M4 rod/nuts/wave washer, M2/M2.5/M3 screws, 4× 6×2 mm magnets).*

> **Christmas Deadline Tip:** Do **NOT** order loose 18650 Li-ion cells from AliExpress China (special battery hazmat shipping takes 3–6 weeks and will miss Dec 25). Buy the 3× 18650 cells locally in Spain, on Amazon.es, or from **NKON.nl**!

---

## Every Electronic Component Inside the Box

### 1. Raspberry Pi 5 (4 GB RAM)
* **Image:** [`images/01_raspberry_pi_5_4gb.jpg`](./images/01_raspberry_pi_5_4gb.jpg)
* **Link:** https://www.raspipc.es/raspberry-pi-5-4gb *(€102.20 + shipping)*
* **Dimensions:** **85.0 × 56.0 × 17.0 mm** (M2.5 mounting holes: **58.0 × 49.0 mm**)
* **Specs:** Quad-core ARM Cortex-A76 @ 2.4 GHz, 4 GB LPDDR4X, 2× Micro-HDMI, 2× 22-pin CSI camera ports, 2× USB 3.0 + 2× USB 2.0, Wi-Fi 5 + BT 5.0, USB-C 5 V power, 40-pin GPIO.

### 2. Official Raspberry Pi Touch Display 2 — 7.0" (`1280×720` DSI, 500 Nits)
* **Link (RaspiPC.es):** https://www.raspipc.es *(~€57.65 incl. IVA — bundle in same cart as Pi 5 & 12 mm riser)*
* **Specs:** Native portrait `720×1280` rotated 90° in Linux DRM/Slint to **`1280×720` (60 Hz, 210 PPI)**, 500 cd/m² anti-glare IPS, 5-finger capacitive touch, native `/sys/class/backlight` dimming, ~2.0–2.5 W, single 22-pin DSI flat ribbon + 2-wire 5 V power (uses **zero USB ports** and **zero Micro-HDMI ports**!).
* **Dimensions:**
  * Outer Outline: **189.32 × 120.24 × ~15.0 mm** *(measure exact unit with calipers before final print)*
  * Active Display Window: **154.56 × 86.94 mm**
  * **Box Width / Bed Fit:** Fits easily on **Creality Ender 3 V3 KE (`220 × 220 mm` bed)** (~`199 × 138 mm` outer block).

### 3. Sony IMX219 8 MP CSI Camera (77° Lens + 22-Pin Pi 5 Cable)
* **Image:** [`images/03_camera_imx219_8mp.jpg`](./images/03_camera_imx219_8mp.jpg)
* **Link:** https://es.aliexpress.com/item/1005007274396582.html *(€9.99 Choice — select `77 Degree`; `130 Degree` backup €11.49)*
* **Dimensions:** **25.0 × 24.0 × 9.0 mm** (M2 mounting holes: **21.0 × 12.5 mm**; lens barrel Ø **8.4 mm**)

### 4. Keyestudio ReSpeaker 2-Mic Pi HAT V1.0 (WM8960 Codec)
* **Image:** [`images/04_respeaker_2mic_hat.jpg`](./images/04_respeaker_2mic_hat.jpg)
* **Link:** https://es.aliexpress.com/item/32902300949.html *(€9.79 Choice)*
* **Dimensions:** **65.0 × 30.0 × 12.0 mm** (2 onboard MEMS mics spaced **58.0 mm** apart; onboard 3.5 mm audio jack + 3× RGB LEDs; plugs onto Pi 5 40-pin GPIO).

### 5. PAM8610 12 V 2×15 W Class-D Amplifier Board (with 3.5 mm Input)
* **Image:** [`images/05_amp_pam8610.jpg`](./images/05_amp_pam8610.jpg)
* **Link:** https://es.aliexpress.com/item/1005013644825297.html *(€3.69 Choice)*
* **Dimensions:** **30.0 × 25.0 × 12.0 mm**

### 6. 12 V → 5 V 5 A USB-C DC-DC Buck Converter *(recommended over 3 A)*
* **Image:** [`images/06_buck_12v_to_5v_usbc.jpg`](./images/06_buck_12v_to_5v_usbc.jpg)
* **Link:** https://es.aliexpress.com/item/1005007805620411.html *(€4.49 Choice — `3 A` version; recommend picking a **`12 V → 5 V 5 A`** USB-C buck ~€4–€6 instead)*
* **Dimensions:** **46.0 × 27.0 × 14.0 mm** (steps 12 V down to 5 V USB-C for the Pi 5 — `5 A` gives full headroom for Pi 5 + 5" screen + IMX219 camera + ReSpeaker HAT without low-voltage throttling).

### 7. 12 V 3 A–5 A EU Wall Power Adapter (5.5×2.1 mm Plug)
* **Image:** [`images/07_psu_12v_5a_eu.jpg`](./images/07_psu_12v_5a_eu.jpg)
* **Link:** https://es.aliexpress.com/item/1005010441923707.html *(~€4.79 for `12V / 3A / EU` or ~€7.50 for `12V / 5A / EU` — `5A` recommended for Pi 5 headroom)*
* **Dimensions:** External wall brick (5.5 × 2.1 mm DC barrel plug).

### 8. Exterior Panel-Mount Pigtails (`10–15 cm` USB-C + Micro-HDMI)
* **Cost:** **~€5.00** total (AliExpress Choice — short flexible `10–15 cm` USB-C male-to-female panel mount + `10–15 cm` Micro-HDMI male-to-female panel mount)
* **Role:** Routes the Pi 5's bottom-edge **USB-C Gadget port** (zero-latency PC link) and **2nd Micro-HDMI port** (external monitor output for Desktop Mode & Moonlight) out to accessible side/rear cutouts, while all **4× USB-A + Gigabit Ethernet (RJ45)** sit flush on the left wall directly! *(Touch Display 2 includes its own 22-pin DSI ribbon, so no internal HDMI screen cable is needed.)*

### 9. DC-022K 5.5×2.1 mm Panel-Mount Female DC Jack (2 pcs, Pre-Wired)
* **Image:** [`images/09_dc_panel_jack.jpg`](./images/09_dc_panel_jack.jpg)
* **Link:** https://es.aliexpress.com/item/1005012665509644.html *(€3.99 Choice — select `5.5x2.1mm`, `2Pcs`)*
* **Dimensions:** Panel cutout Ø **12.0 mm**, internal depth **~22.0 mm**.

### 10. PBS-33B 12 mm Momentary Push Buttons (5 pcs)
* **Image:** [`images/10_push_buttons_12mm.jpg`](./images/10_push_buttons_12mm.jpg)
* **Link:** https://es.aliexpress.com/item/1005009613556356.html *(€3.19 Choice — select `Black Reset / 5PCS` or `Red Reset`)*
* **Dimensions:** Panel cutout Ø **12.2 mm**, internal depth **~24.0 mm**.

### 11. 10 cm 90° Right-Angle 3.5 mm Male-to-Male AUX Cable
* **Image:** [`images/11_aux_cable_90deg.jpg`](./images/11_aux_cable_90deg.jpg)
* **Link:** https://es.aliexpress.com/item/4000465898338.html *(€2.24 Choice)*
* **Dimensions:** **100 mm** long, right-angle 3.5 mm TRS plugs (connects ReSpeaker 3.5 mm out → PAM8610 3.5 mm in).

### 12. Salvaged Echo Dot 3rd Gen (`C78MP8`) 1.6" 4 Ω Full-Range Speaker *(Already Owned — €0)*
* **Image:** [`images/12_echo_dot_3_speaker.jpg`](./images/12_echo_dot_3_speaker.jpg)
* **Dimensions:** Outer frame Ø **~44.0 mm**, cone cutout Ø **38.0 mm**, depth **~26.0 mm** *(measure exact salvaged unit with calipers)*; wired Red (`+`) / Black (`-`) into PAM8610 amp inside Block B's airtight sealed left chamber (~157 mL).

---

## Portable Battery Add-On (Mounts in Block B's Right Bay — Zero Footprint Growth!)

### 13. 3× Branded 18650 Li-ion Cells (3S1P, 3000–3500 mAh, 11.1 V nom / 12.6 V full, ~33 Wh)
* **Recommended Source (Fast EU Delivery):** https://www.nkon.nl/samsung-inr18650-35e-3400mah-8a.html *(Samsung INR18650-35E 3400 mAh — **€2.59/cell**, 3× = **€7.77** + fast EU shipping)*
* **Dimensions (in 3S holder):** **~68.0 × 58.0 × 21.0 mm** (~150 g)

### 14. 3S 18650 Battery Holder + `IP2326` 3S 12.6 V USB-C Boost Charger + `3S 20A` Balanced BMS
* **Cost:** 3S Holder **~€2.00** + `IP2326` 3S 12.6 V USB-C Boost Charger **~€3.00** + `3S 20A` Balanced BMS **~€2.00** (AliExpress Choice)
* **Why `IP2326`:** Takes **5 V** input and boosts cleanly to **12.6 V CC/CV** (and also allows USB-C travel charging directly from any phone brick!). The `3S 20A` BMS stays permanently wired to the cells as an independent hardware safety net.
* **Dimensions:** Charger PCB **~42.0 × 22.0 × 10.0 mm** (mounts with external USB-C charging cutout on Block B's edge)

### 15. `INA219` I2C Voltage & Current Sensor + `KCD11` 10×15 mm Mini Rocker Kill Switch
* **Cost:** `INA219` **~€2.50** + `KCD11` mini rocker switch **~€1.50** (AliExpress Choice)
* **Dimensions:** `INA219` PCB **~25.0 × 22.0 × 6.0 mm** — wires to Pi 5 I2C (`SDA`/`SCL`) so Homepot reads exact battery %, runs 30 s screen sleep → 2 min full shutdown (`POWER_OFF_ON_HALT=1`), and cleanly shuts down at 2% battery. `KCD11` panel cutout: **10 × 15 mm**.

### 16. `D4184` (or `LR7843`) 3.3 V-Compatible MOSFET Switch Module
* **Cost:** **~€1.00** (AliExpress Choice)
* **Role:** Controlled by 1 spare Pi 5 GPIO pin (`GPIO 26`) to switch the charger **ON** below `75%` and **OFF** at `80%` / `90%` / `100%` (Travel Charge).

### 17. `FQP27P06` P-Channel Power MOSFET + `10SQ045` (or `SB560`) Schottky Diodes + 10 kΩ Resistor
* **Cost:** `FQP27P06` pack **~€2.00** + `10SQ045` Schottky diode pack **~€1.50** (AliExpress Choice)
* **Role:** Forms the textbook 0 ms laptop-style **Power-Path Bypass**: whenever 12 V wall power is plugged in, the P-MOSFET switches the battery path **100% OFF** so all load power flows straight from the wall; unplugging switches to battery in microseconds with zero reboot.

### 18. Mini `12 V → 5 V 3 A` Buck Module (Dedicated to Charger)
* **Cost:** **~€1.50** (AliExpress Choice)
* **Role:** Placed after the `D4184` MOSFET to feed clean **5 V** into the `IP2326` 3S boost charger from the 12 V wall brick (kept separate from the Pi 5's own 5 V buck so cutting charge power never affects the Pi!).

### Power-Path & 80% Charge-Cutoff Wiring Diagram
```text
[12 V Wall Jack] ──┬──► [Schottky Diode (10SQ045)] ───────────────────┬──► [PAM8610 Amp + Pi 5 V Buck]
                   │                                                  │
                   └──► [D4184 MOSFET (Pi GPIO 26)]                   │
                             │ (ON < 75%, OFF at 80%/90%)             │
                             ▼                                        │
                    [Mini 12V→5V Buck]                                │
                             │                                        │
                             ▼                                        │
                     [IP2326 3S Charger]                              │
                             │                                        │
                             ▼                                        │
                  [3S 20A BMS + 3× 18650] ──► [INA219] ──► [KCD11] ──► [FQP27P06 P-MOSFET] ──┘
                                            (I2C SDA/SCL) (Kill SW)      ▲ (10 kΩ pull-down;
                                                                          OFF when 12 V wall ON)
```


---

## New Add-Ons & Pi 5 Essentials (Knob + mmWave Radar + Pi 5 Cooling/RTC)

### 19. `EC11` Rotary Encoder + 15 mm Knurled Aluminum Volume Knob
* **Cost:** **~€2.00** (AliExpress Choice — rotary encoder module + 6 mm D-shaft or knurled aluminum cap)
* **Dimensions:** Body **12.0 × 12.0 × 6.0 mm**, bushing `M7 × 0.75` (panel cutout Ø **7.2 mm**, internal depth **~15.0 mm**), knob Ø **15.0 × 17.0 mm**.
* **Role:** Physical rotary volume dial on the right or top-side edge (`±4%` per detent), plus click to play/pause or dismiss alarms, double-click for next track, and long-press to mute mic.
* **Wiring (Pi 5):** `CLK → GPIO 23` (pin 16), `DT → GPIO 24` (pin 18), `SW → GPIO 25` (pin 22), `GND → pin 20`, `+ → 3.3 V` *(only if using a breakout PCB with pull-up resistors; bare EC11 uses Pi internal pull-ups)*.

### 20. `HLK-LD2410C` 24 GHz mmWave Human Presence Radar
* **Cost:** **~€3.50** (AliExpress Choice — `HLK-LD2410C` 5-pin module + 2.54 mm Dupont cable)
* **Dimensions:** **16.0 × 22.0 × 4.0 mm** (5-pin 2.54 mm header: `5V`, `GND`, `OUT`, `RX`, `TX`).
* **Mounting:** Glued or clipped **internally behind the front PLA shell** (`<= 3 mm` plastic wall) — **zero exterior hole needed**; 24 GHz mmWave sees straight through PLA even in pitch darkness or with the camera covered.
* **Wiring (Pi 5):** `5V → 5 V` (pin 2/4), `GND → GND` (pin 6/14), `OUT → GPIO 16` (pin 36, 3.3 V logic), optional UART `TX → GPIO 15` (pin 10 `RXD`) & `RX → GPIO 14` (pin 8 `TXD`, `/dev/ttyAMA0` @ 256000 baud) for exact distance in `cm` and moving/stationary target detection.

### 21. Official Raspberry Pi 5 Active Cooler + 40-Pin 12 mm Tall Stacking Header
* **Links:**
  * Official Pi 5 Active Cooler (Amazon.es, fast delivery): https://www.amazon.es/dp/B0GCT3VKRB **€9.99**
  * 40-Pin 12 mm GPIO Riser (RaspiPC.es): https://www.raspipc.es/1904 **€2.66**
* **Role:** Keeps the Pi 5 cool under continuous OpenCV/MediaPipe camera vision & Desktop Mode coding inside a closed 3D-printed shell, while raising the ReSpeaker 2-Mic HAT cleanly above the fan *(check `hat_gap` in `cad2/config.scad`)*. Drops to 0 RPM during wake/calls/meeting recordings while CPU `< 75°C`.

### 22. Raspberry Pi 5 RTC Backup Battery (`ML2020` 2-Pin JST)
* **Cost:** **~€4.50** (RaspiPC.es)
* **Role:** Plugs straight into the Raspberry Pi 5 onboard `BAT` header so clock and alarms stay accurate across power cuts or travel with no Wi-Fi.

### 23. Pimoroni NVMe Base (`PIM699`) + Lexar NM620 `512 GB` M.2 2280 NVMe SSD
* **Links:**
  * Pimoroni NVMe Base (Amazon.es): https://www.amazon.es/dp/B0CTK1RLN5 **€24.49**
  * Lexar NM620 512 GB M.2 2280 (Amazon.es): https://www.amazon.es/dp/B093CN3P9V **€82.99** *(or PNY CS1030 500 GB **€74.99**: https://www.amazon.es/dp/B08M25YBY3)*
* **Dimensions:** Same `85 × 56 mm` footprint mounted underneath the Pi 5 (~`+7 mm` standoff height below Pi 5 PCB). Holds the OS, Desktop Mode, coding repos/branches, offline 2B/3B LLMs, offline wikis, and `Movies/` + `Series/` (~455+ GB free!).

### Complete Conflict-Free Raspberry Pi 5 GPIO Pin Map

| Signal / Device | BCM GPIO | Physical Pin | Notes |
| :--- | :---: | :---: | :--- |
| **I2C (`SDA`, `SCL`)** — ReSpeaker WM8960 + `INA219` | `GPIO 2`, `GPIO 3` | `3`, `5` | Shared I2C bus (`3.3 V`) |
| **4 Side Buttons** — `POWER`, `MUTE`, `MODE`, **`AUX_MODE`** | `GPIO 17`, `GPIO 27`, `GPIO 22`, **`GPIO 6`** | `11`, `13`, `15`, **`31`** | Active-low with internal pull-up; `AUX_MODE` cycles `EC11` knob modes |
| **ReSpeaker 2-Mic HAT LED Power** | `GPIO 5` | `29` | HAT power enable for APA102 LEDs |
| **ReSpeaker 2-Mic HAT APA102 SPI** (`MOSI`, `SCLK`) | `GPIO 10`, `GPIO 11` | `19`, `23` | Enable SPI in `raspi-config` |
| **ReSpeaker 2-Mic HAT I2S Audio** | `GPIO 18`, `19`, `20`, `21` | `12`, `35`, `38`, `40` | `BCLK`, `LRCLK`, `DIN`, `DOUT` |
| **`EC11` Volume Knob** (`CLK`, `DT`, `SW`) | `GPIO 23`, `GPIO 24`, `GPIO 25` | `16`, `18`, `22` | Quadrature encoder + push switch |
| **`LD2410C` Radar `OUT`** (Presence) | `GPIO 16` | `36` | `3.3 V` HIGH = human present |
| **`LD2410C` Radar UART** (`TXD`, `RXD`, optional) | `GPIO 14`, `GPIO 15` | `8`, `10` | `/dev/ttyAMA0` @ `256000` baud |
| **`D4184` Battery Charge Cutoff** | `GPIO 26` | `37` | Switches `IP2326` charger at `80%`/`90%`/`100%` |
