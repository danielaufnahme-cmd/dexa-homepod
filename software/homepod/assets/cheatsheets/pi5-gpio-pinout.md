# Pi 5 GPIO pinout

The 40-pin header seen from above, pin 1 next to the SD card end. Pins this HomePod uses are marked.

## HomePod pin assignment

| GPIO | Pin | Use | Config |
|------|-----|-----|--------|
| 17 | 11 | POWER button | [buttons] power |
| 27 | 13 | MUTE button | [buttons] mute |
| 22 | 15 | MODE button | [buttons] mode |
| 6 | 31 | AUX button (knob mode) | [buttons] aux_mode |
| 23 | 16 | Knob CLK (A) | [knob] clk_gpio |
| 24 | 18 | Knob DT (B) | [knob] dt_gpio |
| 25 | 22 | Knob switch | [knob] sw_gpio |
| 16 | 36 | Radar OUT | [radar] out_gpio |
| 26 | 37 | Charge cut-off | [power] charge_cutoff_gpio |
| 14 / 15 | 8 / 10 | Radar UART (ttyAMA0) | [radar] uart_device |
| 2 / 3 | 3 / 5 | I2C-1: INA219 battery monitor | [power] i2c_bus |

Buttons are active low with the internal pull-up: wire them between the GPIO pin and GND.

## Full header

| Left | Pin | Pin | Right |
|------|-----|-----|-------|
| 3V3 | 1 | 2 | 5V |
| GPIO2 SDA | 3 | 4 | 5V |
| GPIO3 SCL | 5 | 6 | GND |
| GPIO4 | 7 | 8 | GPIO14 TXD |
| GND | 9 | 10 | GPIO15 RXD |
| GPIO17 POWER | 11 | 12 | GPIO18 |
| GPIO27 MUTE | 13 | 14 | GND |
| GPIO22 MODE | 15 | 16 | GPIO23 KNOB A |
| 3V3 | 17 | 18 | GPIO24 KNOB B |
| GPIO10 MOSI | 19 | 20 | GND |
| GPIO9 MISO | 21 | 22 | GPIO25 KNOB SW |
| GPIO11 SCLK | 23 | 24 | GPIO8 CE0 |
| GND | 25 | 26 | GPIO7 CE1 |
| GPIO0 ID_SD | 27 | 28 | GPIO1 ID_SC |
| GPIO5 | 29 | 30 | GND |
| GPIO6 AUX | 31 | 32 | GPIO12 |
| GPIO13 | 33 | 34 | GND |
| GPIO19 | 35 | 36 | GPIO16 RADAR |
| GPIO26 CUTOFF | 37 | 38 | GPIO20 |
| GND | 39 | 40 | GPIO21 |

## Notes

- All GPIO pins are 3.3 V. Never feed 5 V into a GPIO.
- Pins 27 and 28 are reserved for HAT EEPROMs.
- Check a line with `gpioinfo` and `gpioget gpiochip0 17`.
