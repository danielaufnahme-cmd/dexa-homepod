# Product renders (Blender, headless)

Rebuild all four pictures in `docs/images/` (`model_front/back/closed/inside.png`):

    ./cad2/render/build.sh        # = export_parts.sh (OpenSCAD -> STL cache) + render.py for each shot

Needs `openscad` and `blender` (Cycles, uses the GPU if there is one). STLs go to `~/.cache/dexa_work/render/stl`.
`parts.scad` exports each electronics part alone and leaves out the plug / cable stand-in blocks
(`c_ports()` -40..0 mm boxes, `c_plugs()`, the charge-plug box of `c_ip2326()`).
The display shows `/tmp/.../40_slide_home.png` if present, else `docs/images/ui/home.png` (override: `UI_IMAGE=...`).
One shot: `blender -b -P render.py -- front [--samples 64 --res 800 --out x.png]`.
