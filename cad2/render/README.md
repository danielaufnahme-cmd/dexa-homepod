# Product renders (Blender, headless)

Rebuild the v3 pictures in `cad2/render/out_v3/` (`model_front/back/closed/inside/knob/ports.png`; `docs/images/` is never written):
`model_*_fabric.png` are the older v3.0 renders with the cloth-covered grille panel (kept for comparison).

    ./cad2/render/build.sh        # = export_parts.sh (OpenSCAD -> STL cache) + render.py for each shot

Needs `openscad` and `blender` (Cycles, uses the GPU if there is one). STLs go to `~/.cache/dexa_work/render/stl_v3` (all OpenSCAD and Blender jobs run at idle priority on cores 22–23, Blender CPU-only via `CPU_ONLY=1`).
`parts.scad` exports each electronics part alone and leaves out the plug / cable stand-in blocks
(`c_ports()` -40..0 mm boxes, `c_plugs()`, the charge-plug box of `c_ip2326()`).
The display shows `/tmp/.../40_slide_home.png` if present, else `docs/images/ui/home.png` (override: `UI_IMAGE=...`).
One shot: `CPU_ONLY=1 blender -b -P render.py -- front [--samples 64 --res 800 --out x.png]`. Shots: front back closed inside knob ports side screen.
