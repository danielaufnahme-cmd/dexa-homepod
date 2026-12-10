# Dexa HomePod Desktop Mode

Desktop Mode turns the HomePod into a small Wayland desktop (MangoWC on DRM) on the 7" display and an
optional external Micro-HDMI monitor. The speaker UI (`homepot`) is stopped while it runs.

## Commands (installed to `/usr/local/bin` by `install.sh`)

- `homepod-desktop`: `systemctl stop homepot`, then starts `mango` with `mango.conf` and `autostart.sh`.
  From a Linux console it runs in that console; over SSH it starts on VT2 (`HOMEPOD_DESKTOP_VT`).
- `homepod-start`: ends the desktop apps and MangoWC, then `sudo systemctl start homepot`. Works from any terminal or SSH.
- `game-stream.sh [app]` (in `/opt/homepot/desktop/`): sends Wake-on-LAN to `[desktop] pc_mac`, waits up to 90 s for Sunshine
  on port 47989 at `[desktop] sunshine_host`, then runs `moonlight-qt stream <host> Desktop --1080 --fps 60`.

`install.sh` adds `/etc/sudoers.d/homepod-desktop` so the user who ran `sudo ./install.sh` can stop/start `homepot` and run
`openvt` without a password. Without it, the commands ask for your password.

## Movies from the speaker UI (display hand-over)

The speaker UI owns the screen (DRM master), so `mpv` cannot draw beside it. On the device, with no Wayland/X session and
no `[movies] pre_play` hook, Tools -> Movies therefore hands the screen to this Desktop Mode helper:

1. The app writes `/var/lib/homepot/state/cinema-request` (`key=value` lines: token, issued, file, start, max_seconds,
   audio_device, alang, slang) and starts `sudo -n homepod-desktop --from-service`. That is the sudo rule that already
   exists; there is no new rule and no new argument.
2. The helper stops `homepot`, starts MangoWC as usual, then (in the root session unit) checks the request (fresh within
   120 s, a video file, safe option values, then deletes it), waits for the compositor's Wayland socket (25 s), and runs
   `mpv` as the desktop user under `timeout` (`[movies] handover_max_minutes`, default 480).
3. It writes `/run/homepod-movie/result` (`token`, `status` = ok / crashed / timeout / failed, `exit`, `elapsed`) and ALWAYS
   ends MangoWC and runs `systemctl start homepot` (also on a crash, a hang, no compositor, a bad request, or a signal).
4. After the restart the app reads the result, updates the resume position and toasts a crash or time limit.

If the helper never takes over (sudo rule missing), the app notices after 30 s, deletes the request and keeps the screen.
Quit the movie with `q` or a CEC remote; mpv ending returns to the speaker UI.
UNVERIFIED on hardware: the Wayland socket name, `mpv --vo=gpu` under MangoWC on the Pi 5, and that the DRM master is
free quickly enough for `homepot` after MangoWC ends. Tested here with stub `mpv` / `systemctl` / `runuser`
(`cargo test -p homepot cinema`).

## Files

- `mango.conf`: translated from `~/.config/hypr/hyprland.lua` and `extras.lua`. Installed to `/opt/homepot/desktop/mango.conf`.
- `autostart.sh`: starts the `cliphist` clipboard watchers, `waybar` / `dunst` if installed, and, when an `HDMI-A-*` output is connected
  (checked in `/sys/class/drm`), the aux deck `/opt/homepot/bin/homepod-aux --output DSI-1` (only if that file is executable).
  `homepod-aux` is the `aux_deck` crate (`cargo build --release -p aux_deck`); `install.sh` / `update.sh` install it to
  `/opt/homepot/bin/homepod-aux` and add the udev rule for `/dev/uinput` (group `input`, the desktop user is already in it).
  CLI: `--output <name>` (fullscreen on that output), `--windowed`, `--render-screenshots <dir>`, `--help`.
  Settings and Stream Deck tiles: `~/.config/homepod-aux/deck.toml`.
  `--output` asks winit for fullscreen on the named Wayland output (found by its name, e.g. `DSI-1`). If the compositor ignores
  that, pin the window with a rule. It is already at the end of `mango.conf`, marked `# UNVERIFIED` (the keys `monitor` and
  `is_fullscreen` are not confirmed by the docs):

  ```
  window_rule=app_id:^homepod-aux$,monitor:DSI-1,is_fullscreen:1,is_floating:0
  ```
  Touchpad gestures: one finger moves and taps, two fingers scroll (drag), pinch (Ctrl + wheel zoom) and right-click (tap).
  Two fingers need the touch controller's separate touch points; the app reads them from the window system (winit `Touch`
  events) and checks at run time whether any arrive. Without them (a mouse, a single-touch panel) the buttons (Left, Right,
  Scroll) do the same job. UNVERIFIED on hardware: several touch ids from the Pi's DSI touch controller under MangoWC.
- `powermenu-action.sh`, `focused-output.sh`: small helpers used by the power menu (Super+M) and the monitor screenshot (Super+Shift+P).

## Differences from the Hyprland setup

All values in the requested list matched the user's files. These things differ or were adapted:

- Terminal: Hyprland used `kitty`, Desktop Mode uses `foot`. Browser: `zen-browser` there, `chromium` here. File manager: `dolphin` there, `pcmanfm` here.
  Launcher: `wofi` / custom script there, `fuzzel` here. Lock: `hyprlock` there, `swaylock` here. Power menu: custom script there, a `fuzzel --dmenu` menu here.
- Super+V is the `cliphist` picker (as in `extras.lua`; the `hyprland.lua` float-toggle on V is commented out there).
- Layout: dwindle with `preserve_split` exists in MangoWC only as the separate `dwindle` layout; `tile` is used, `scroller` on tags 3-4. Super+J cycles `circle_layout` instead of toggling the split.
- Workspaces: Hyprland had 20 workspaces over two monitors (`hypr-ws` script); MangoWC has 9 tags, so key 0 maps to tag 9.
- Monitor lines: the PC's DP-4 / HDMI-A-2 were replaced by `DSI-1` (1280x720) and `HDMI-A-1` (1920x1080, to the right).
- `extras.lua` window rules also float `xdg-desktop-portal-gtk` and `kvantummanager`; kept. The `Select.*` and `Open Folder` dialog titles were kept as well.
- Not translated (not in the requested list): Super+B voxtype, Super+. emoji, Super+Shift+M wayscriber, Super+P pseudo-tile, the `epic-mouse-v1` device rule,
  `hyprpaper`, per-key `swayosd` OSD (media keys call `wpctl` / `brightnessctl` directly), HDR setting, XWayland drag fix, `hyprland-run` rule.
- Shadow colour `0x66000000` is ARGB in Hyprland; MangoWC colours are RGBA, so it is `0x00000066`.
- Animations: Hyprland speeds (2.5 / 1.5 in 100 ms units) are written as 250 / 150 ms. The curve is `0.23,1.0,0.32,1.0`.
- Blur: Hyprland blurred only bar, launcher, notifications, rofi and swayosd layers; the same set is used here (`waybar`, `fuzzel`, `notifications`, `swayosd`).

## MangoWC option check

All 84 former `# UNVERIFIED` markers in `mango.conf` were checked against the MangoWC wiki and default config
(the project moved from DreamMaoMao/mangowc to `mangowm/mango`) on 2026-12-09. Sources:

- https://github.com/mangowm/mango/wiki (pages: visuals-theming, visuals-effects, visuals-animations, configuration-monitors,
  configuration-input, configuration-miscellaneous, configuration-basics, window-management-layouts, window-management-rules,
  bindings-keys, bindings-mouse-gestures)
- https://raw.githubusercontent.com/mangowm/mango/main/assets/config.conf (default config)
- https://www.linuxcompatible.org/story/mangowc-0180-adds-toml-config-autoreload-and-keynaming-overhaul/ (0.18.0 renames)

Important: MangoWC 0.18.0 renamed most options to snake_case (`migrate-config-keys.sh` ships with it). `mango.conf` now uses the
new names, so it needs MangoWC >= 0.18.0. A build from an older tag would need the old names (gappih, borderpx, windowrule ...).

Confirmed unchanged (name and value format): `border_radius`, `focused_opacity`, `unfocused_opacity`, `shadows`, `shadows_size`,
`shadows_blur`, `blur`, `blur_layer`, `blur_params_num_passes`, `blur_params_radius`, `blur_params_saturation`, `animations`,
`layer_animations`, `animation_type_open/close`, `layer_animation_type_open/close`, `zoom_initial_ratio`, `animation_fade_in/out`,
`animation_duration_open/close/move/tag`, `animation_curve_open/close/move/tag/focus` (cubic bezier `x1,y1,x2,y2`),
`tag_animation_direction` (1 = horizontal), `new_is_master`, `scroller_default_proportion`, `xkb_rules_layout`, `repeat_rate`,
`repeat_delay`, `trackpad_natural_scrolling`, `mouse_natural_scrolling`, `tap_to_click`, `env=NAME,value`,
`bind=MODS,key,command,args` (mods SUPER/CTRL/ALT/SHIFT/NONE joined with `+`), `mousebind=MODS,btn_left,moveresize,curmove|curresize`,
`axisbind=MODS,UP|DOWN,command`, `gesturebind=MODS,direction,fingers,command` (3 fingers allowed), dispatchers `spawn`, `spawn_shell`,
`killclient`, `togglefullscreen`, `togglefloating`, `focusdir`, `resizewin`, `view`, `tag`, `switch_layout`, `viewtoleft_have_client`,
`viewtoright_have_client`. Colours are `0xRRGGBBAA` (confirmed). Tags: `tag_num` defaults to 9, masks are 1-9 (no tag 10).

Corrected (old -> new):

- `monitorrule=name:DSI-1,...` -> `monitor_rule=name:^DSI-1$,...` (same for HDMI-A-1; `name` is a regex)
- `gappih/gappiv/gappoh/gappov` -> `gap_inner_horizontal/gap_inner_vertical/gap_outer_horizontal/gap_outer_vertical`
- `borderpx` -> `border_px`; `bordercolor` -> `border_color`; `focuscolor` -> `focus_color`; `rootcolor` -> `root_color`; `urgentcolor` -> `urgent_color`
- `shadowscolor` -> `shadows_color`; added `shadow_only_floating=0` (default 1 shadows only floating windows)
- `tagrule=` -> `tag_rule=`; `fadein_begin_opacity/fadeout_begin_opacity` -> `fade_in_begin_opacity/fade_out_begin_opacity`
- `sloppyfocus` -> `sloppy_focus`; `warpcursor` -> `warp_cursor`
- `layerrule=noanim:1,layer_name:selection` -> `layer_rule=no_animation:1,layer_name:selection`
- `layerrule=blur:1,layer_name:waybar|fuzzel|notifications|swayosd` -> removed: layer rules have no `blur` key (only `no_blur`);
  `blur_layer=1` blurs all layer surfaces, which covers the same set here
- `windowrule=` -> `window_rule=`; keys `isfloating` -> `is_floating`, `appid` -> `app_id`, `offsetx/offsety` -> `offset_x/offset_y`;
  `isnamedscratchpad:0` dropped from the pavucontrol rule (it is `is_named_scratchpad`, and 0 is the default)
- Trailing commas removed from `killclient`, `togglefullscreen`, `togglefloating`, `switch_layout` binds (the docs write them without)
- Super+J (`switch_layout`) is documented but cycles `circle_layout`; added `circle_layout=tile,scroller`

Still unverified:

- Autostart: `homepod-desktop` now starts `mango -c <conf>` only and `mango.conf` carries `exec_once=/opt/homepot/desktop/autostart.sh`
  (the unconfirmed `-s` flag is gone). The `exec_once` spelling itself is marked `# UNVERIFIED` in `mango.conf`; check the MangoWC docs on the Pi.
- `homepod-aux --output DSI-1` in `autostart.sh`: the CLI is real now, but fullscreen placement on DSI-1 and the `window_rule` snippet above
  are untested on the Pi (the window's app_id is `homepod-aux`).
- Behaviour not tested on hardware: swipe direction of the two `gesturebind` lines (left -> next tag), several `window_rule` lines matching
  one window (merge order), and `mango -p` validation of the file. Run `mango -c /opt/homepot/desktop/mango.conf -p` on the Pi.

## Install notes

Bookworm has no `mangowc` package that we know of. `install.sh --build-mango` builds wlroots 0.19, scenefx and MangoWC under `/usr/local`
(recipe in `deploy/lib.sh`, function `build_mangowc`); it is untested on the Pi 5.
