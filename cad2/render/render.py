# Blender (headless) renderer for the FOLD speaker pictures.
#   blender -b -P render.py -- <shot> [--samples N] [--res W] [--out file.png]
# shots: front back closed inside   (STLs come from export_parts.sh)
import bpy, bmesh, sys, os, math, glob, time
from mathutils import Vector, Matrix
from bpy_extras.object_utils import world_to_camera_view

HERE = os.path.dirname(os.path.abspath(__file__))
STL = os.path.expanduser(os.environ.get("STL", "~/.cache/dexa_work/render/stl_v3"))
IMG = os.path.abspath(os.path.join(HERE, "..", "..", "docs", "images"))
# The screen picture: the full-size home screen from the README images (UI_IMAGE overrides it).
UI = os.environ.get("UI_IMAGE") or os.path.join(IMG, "ui", "home_full.png")
if not os.path.exists(UI):
    UI = os.path.join(IMG, "ui", "home.png")

argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
shot = argv[0] if argv else "front"
def opt(name, default):
    return argv[argv.index(name) + 1] if name in argv else default
SAMPLES = int(opt("--samples", 320)); RESX = int(opt("--res", 1600))
OUT = opt("--out", os.path.join(HERE, "out_v3", f"model_{shot}.png"))   # v3: never into docs/images
os.makedirs(os.path.dirname(os.path.abspath(OUT)), exist_ok=True)

# shot: (hinge angle folder, camera direction (from target), lens, margin, exploded)
SHOTS = {
    "front":  dict(ang=50,  dir=(-0.62, -0.78, 0.26), lens=85, aspect=4/3),
    "back":   dict(ang=50,  dir=(0.62, 0.78, 0.24),  lens=85, aspect=4/3),
    "closed": dict(ang=0,   dir=(-0.55, -0.62, 0.55), lens=85, aspect=4/3),
    "screen": dict(ang=50, dir=(0, -1, 0), lens=85, aspect=16/9),
    "inside": dict(ang=180, dir=(-0.25, -0.55, 0.80), lens=70, aspect=3/2, explode=True),
    # close-up of the hero knob and the top-edge buttons
    "knob":   dict(ang=50, dir=(-0.80, 0.20, 0.56), lens=100, aspect=4/3, focus=("hero_knob", "c_buttons"), margin=0.10),
    "side":   dict(ang=50, dir=(-1.0, -0.12, 0.18), lens=85, aspect=4/3),
    # straight at the four top-edge buttons (all caps and icons fully visible)
    "buttons": dict(ang=0, dir=(0.12, 1.0, 0.0), lens=85, aspect=16/9, focus=("c_buttons",), margin=0.22),
    "ports":  dict(ang=50, dir=(1.0, -0.25, 0.25), lens=85, aspect=4/3),
}
S = SHOTS[shot]

# ---------------------------------------------------------------- materials
def hexc(h, a=1.0):
    h = h.lstrip("#"); r, g, b = (int(h[i:i+2], 16) / 255 for i in (0, 2, 4))
    f = lambda c: c ** 2.2
    return (f(r), f(g), f(b), a)

MATS = {}
def mat(name, color, rough=0.5, metal=0.0, plastic_layers=False, coat=0.0, spec=0.5):
    m = bpy.data.materials.new(name); m.use_nodes = True
    nt = m.node_tree; bsdf = nt.nodes["Principled BSDF"]
    bsdf.inputs["Base Color"].default_value = hexc(color)
    bsdf.inputs["Roughness"].default_value = rough
    bsdf.inputs["Metallic"].default_value = metal
    bsdf.inputs["Coat Weight"].default_value = coat
    if "Specular IOR Level" in bsdf.inputs: bsdf.inputs["Specular IOR Level"].default_value = spec
    if plastic_layers:   # subtle printed-layer relief + roughness variation
        tc = nt.nodes.new("ShaderNodeTexCoord")
        mp = nt.nodes.new("ShaderNodeMapping"); mp.inputs["Scale"].default_value = (0.0, 0.0, 1.0)
        nt.links.new(tc.outputs["Object"], mp.inputs["Vector"])
        wv = nt.nodes.new("ShaderNodeTexWave"); wv.wave_profile = 'SAW'
        wv.inputs["Scale"].default_value = 1 / 0.9 * 1000 / 1000 * 1.0   # object units are mm*0.001 -> set below
        wv.inputs["Distortion"].default_value = 0.3; wv.inputs["Detail"].default_value = 1.0
        wv.inputs["Detail Scale"].default_value = 3.0
        nt.links.new(mp.outputs["Vector"], wv.inputs["Vector"])
        bump = nt.nodes.new("ShaderNodeBump"); bump.inputs["Strength"].default_value = 0.12
        bump.inputs["Distance"].default_value = 0.0003
        nt.links.new(wv.outputs["Fac"], bump.inputs["Height"])
        nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
        mr = nt.nodes.new("ShaderNodeMapRange"); mr.inputs["To Min"].default_value = rough - 0.06; mr.inputs["To Max"].default_value = rough + 0.06
        nt.links.new(wv.outputs["Fac"], mr.inputs["Value"]); nt.links.new(mr.outputs["Result"], bsdf.inputs["Roughness"])
    MATS[name] = m
    return m

# part name -> material. Scale: 1 BU = 1 m (STL mm * 0.001)
def fabric_mat(name, color):
    # acoustic cloth: fine woven bump + soft sheen
    m = bpy.data.materials.new(name); m.use_nodes = True; nt = m.node_tree; b = nt.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = hexc(color); b.inputs["Roughness"].default_value = 0.95
    if "Sheen Weight" in b.inputs: b.inputs["Sheen Weight"].default_value = 0.25; b.inputs["Sheen Roughness"].default_value = 0.4
    tc = nt.nodes.new("ShaderNodeTexCoord")
    w1 = nt.nodes.new("ShaderNodeTexWave"); w1.wave_type = 'BANDS'; w1.bands_direction = 'X'; w1.inputs["Scale"].default_value = 500
    w2 = nt.nodes.new("ShaderNodeTexWave"); w2.wave_type = 'BANDS'; w2.bands_direction = 'Y'; w2.inputs["Scale"].default_value = 500
    nz = nt.nodes.new("ShaderNodeTexNoise"); nz.inputs["Scale"].default_value = 2500
    for t in (w1, w2, nz): nt.links.new(tc.outputs["Object"], t.inputs["Vector"])
    mx = nt.nodes.new("ShaderNodeMath"); mx.operation = 'MULTIPLY'
    nt.links.new(w1.outputs["Fac"], mx.inputs[0]); nt.links.new(w2.outputs["Fac"], mx.inputs[1])
    ad = nt.nodes.new("ShaderNodeMath"); ad.operation = 'ADD'
    nt.links.new(mx.outputs[0], ad.inputs[0]); nt.links.new(nz.outputs["Fac"], ad.inputs[1])
    bump = nt.nodes.new("ShaderNodeBump"); bump.inputs["Strength"].default_value = 0.35; bump.inputs["Distance"].default_value = 0.0002
    nt.links.new(ad.outputs[0], bump.inputs["Height"]); nt.links.new(bump.outputs["Normal"], b.inputs["Normal"])
    MATS[name] = m

def build_materials():
    mat("sand", os.environ.get("C_BODY", "#1c1d1f"), 0.55, plastic_layers=True, spec=0.35)     # black PLA (body; name kept)
    mat("face", os.environ.get("C_FACE", "#121314"), 0.5, plastic_layers=True, spec=0.4)       # black PLA (screen face, grille panel)
    mat("plate", os.environ.get("C_PLATE", "#18191b"), 0.6, plastic_layers=True, spec=0.35)
    fabric_mat("fabric", "#2a2b2e")
    mat("caps", "#17181a", 0.45, spec=0.4)            # black PBS-33B caps
    mat("felt", "#3c3d41", 0.95, spec=0.1)
    mat("rubber", "#141414", 0.7, spec=0.2)
    mat("amber", os.environ.get("C_KNOB", "#1c1d1f"), 0.42, plastic_layers=True)   # hero knob, black now (name kept)
    mat("steel", "#c9ccd1", 0.28, metal=1.0)
    mat("brushed", "#b9bdc4", 0.38, metal=1.0)
    mat("glass", "#060708", 0.12, coat=0.0, spec=0.35)   # the real glass border is black; soft reflection
    mat("pcb_green", "#2a6a4c", 0.45, coat=0.4)
    mat("pcb_red", "#94403d", 0.45, coat=0.4)
    mat("pcb_blue", "#31609c", 0.45, coat=0.4)
    mat("pcb_purple", "#6d5a92", 0.45, coat=0.4)
    mat("pcb_teal", "#2c8d7c", 0.45, coat=0.4)
    mat("black", "#17181a", 0.5)
    mat("ssd", "#2b2d31", 0.4)
    mat("cell", "#2f7e8a", 0.3, coat=0.5)
    mat("speaker", "#5a5d63", 0.5)
    mat("pink", "#b8798f", 0.55)

PART_MAT = {
 "screen_shell_face": "face", "screen_shell_body": "sand", "screen_plate": "plate", "screen_clips": "plate",
 "speaker_tub": "sand", "speaker_lid": "plate", "grille_panel": "face",
 "clamp_ring": "plate", "knob": "sand", "rod_cap": "sand", "hero_knob": "amber",
 "rod": "steel", "washer": "sand", "dotsA": "felt", "dotsB": "felt", "feet": "rubber",
 "c_screen": "glass", "c_pi": "pcb_green", "c_nvme": "ssd", "c_cooler": "brushed", "c_header": "black",
 "c_hat": "pcb_red", "c_ports": "steel", "c_camera": "black", "c_radar": "pcb_teal", "c_buck": "pcb_purple",
 "c_amp": "pcb_blue", "c_jack": "steel", "c_buttons": "caps", "c_encoder": "black", "c_pigtails": "black",
 "c_mic_tubes": "pink", "c_driver": "speaker", "c_cells": "cell", "c_ip2326": "pcb_blue", "c_bms": "pcb_blue",
 "c_rocker": "black",
}

# ---------------------------------------------------------------- scene
bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
build_materials()

def load(name, ang):
    f = os.path.join(STL, str(ang), name + ".stl")
    bpy.ops.wm.stl_import(filepath=f)
    o = bpy.context.object; o.name = name
    o.scale = (0.001,) * 3
    bpy.ops.object.transform_apply(scale=True)
    me = o.data
    bm = bmesh.new(); bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=0.00001 * 1.0)
    bm.to_mesh(me); bm.free()
    for p in me.polygons: p.use_smooth = True
    o.data.materials.append(MATS[PART_MAT[name]])
    return o

objs = {}
ang = S["ang"]
for n in PART_MAT:
    if os.path.exists(os.path.join(STL, str(ang), n + ".stl")):
        objs[n] = load(n, ang)
for o in objs.values():
    bpy.context.view_layer.objects.active = o; o.select_set(True)
bpy.ops.object.shade_smooth_by_angle(angle=math.radians(38))
bpy.ops.object.select_all(action='DESELECT')

def bbox(ob_list):
    pts = [o.matrix_world @ Vector(c) for o in ob_list for c in o.bound_box]
    return Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts))), \
           Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))

# ---------------------------------------------------------------- UI on the screen
def screen_quad():
    g = objs["c_screen"]; me = g.data
    mw = g.matrix_world
    ctr = sum((mw @ v.co for v in me.vertices), Vector()) / len(me.vertices)
    # front glass face = largest face whose normal points towards the viewer side (-y / up for closed)
    best = None
    for p in me.polygons:
        n = (mw.to_3x3() @ p.normal).normalized()
        if best is None or p.area > best[0] and False: pass
    groups = {}
    for p in me.polygons:
        k = tuple(round(x, 2) for x in p.normal)
        g = groups.setdefault(k, [0.0, Vector(), p.normal.copy()]); g[0] += p.area; g[1] += p.center * p.area
    top = sorted(groups.values(), key=lambda g: -g[0])[:2]
    cands = [((mw.to_3x3() @ g[2]).normalized(), mw @ (g[1] / g[0])) for g in top]
    # outward = the face whose centre is closer to the front: A's outer face is away from the device centre
    dev_c = sum((mw @ v.co for o in (objs["screen_plate"],) for v in o.data.vertices), Vector()) / len(objs["screen_plate"].data.vertices)
    n_out, fc = max(cands, key=lambda c: (c[1] - dev_c).dot(c[0]))
    # display axes from the glass itself: the blocks only rotate about X, so the glass's long edge is world X
    right = Vector((1, 0, 0)); up = n_out.cross(right).normalized()
    cam = objs["c_camera"]; cc = sum((cam.matrix_world @ v.co for v in cam.data.vertices), Vector()) / len(cam.data.vertices)
    if up.dot(cc - fc) < 0: up, right = -up, -right        # top of the UI towards the camera / mic holes
    # picture = the active area scr_win 154.56 x 86.94, centred on the glass (scr_win_off = 0); the window
    # is 2 mm larger per side (scr_win_m), so a 2 mm band of the black glass shows round it, as on the real unit
    u0, u1, v0, v1 = -77.28e-3, 77.28e-3, -43.47e-3, 43.47e-3
    c = fc + n_out * 0.00005
    e = 0.0
    corners = [(u0 - e, v0 - e), (u1 + e, v0 - e), (u1 + e, v1 + e), (u0 - e, v1 + e)]
    verts = [c + right * u + up * v for u, v in corners]
    mesh = bpy.data.meshes.new("ui"); mesh.from_pydata(verts, [], [(0, 1, 2, 3)])
    uv = mesh.uv_layers.new(name="UV")
    for i, (u, v) in enumerate(corners): uv.data[i].uv = ((u - u0) / (u1 - u0), (v - v0) / (v1 - v0))
    ob = bpy.data.objects.new("ui", mesh); sc.collection.objects.link(ob)
    m = bpy.data.materials.new("ui"); m.use_nodes = True; nt = m.node_tree
    b = nt.nodes["Principled BSDF"]
    t = nt.nodes.new("ShaderNodeTexImage"); t.image = bpy.data.images.load(UI); t.interpolation = 'Cubic'
    t.extension = 'EXTEND'
    b.inputs["Base Color"].default_value = (0, 0, 0, 1)
    gm = nt.nodes.new("ShaderNodeGamma"); gm.inputs["Gamma"].default_value = float(os.environ.get("UI_GAMMA", 1.0))   # AgX lifts darks: keep PNG contrast
    nt.links.new(t.outputs["Color"], gm.inputs["Color"]); nt.links.new(gm.outputs["Color"], b.inputs["Emission Color"])
    b.inputs["Emission Strength"].default_value = float(os.environ.get("UI_EMIT", 1.3))
    b.inputs["Roughness"].default_value = 0.25; b.inputs["Specular IOR Level"].default_value = float(os.environ.get("UI_SPEC", 0.06))
    b.inputs["Coat Weight"].default_value = 0.0; b.inputs["Coat Roughness"].default_value = 0.08
    ob.data.materials.append(m)
    return ob, n_out, fc, right, up, (u1 - u0, v1 - v0)
ui_ob, ui_n_, ui_c, ui_r, ui_u, ui_wh = screen_quad()
objs["ui"] = ui_ob; ui_n = ui_n_

# ---------------------------------------------------------------- exploded layout
def explode():
    # flat book pose: everything lies on the table, inner sides up. Lift layers in z.
    z = lambda n, dz: objs[n].location.__iadd__(Vector((0, 0, dz * 0.001))) if n in objs else None
    for n in ("screen_plate", "speaker_lid"): z(n, 0)
EXPLODE = S.get("explode")
if EXPLODE:
    exec(open(os.path.join(HERE, "explode.py")).read())

# ---------------------------------------------------------------- floor, lights, camera
vis = list(objs.values())
mn, mx = bbox(vis)
ctr = (mn + mx) / 2
size = max((mx - mn).length, 0.1)

fl = bpy.data.meshes.new("floor"); 
R = 6.0
fl.from_pydata([(-R, -R, 0), (R, -R, 0), (R, R, 0), (-R, R, 0)], [], [(0, 1, 2, 3)])
floor = bpy.data.objects.new("floor", fl); sc.collection.objects.link(floor)
fm = bpy.data.materials.new("floor"); fm.use_nodes = True
fb = fm.node_tree.nodes["Principled BSDF"]; fb.inputs["Base Color"].default_value = (0.60, 0.585, 0.56, 1); fb.inputs["Roughness"].default_value = 0.85
floor.data.materials.append(fm)
floor.location.z = mn.z - 0.0005

# world: soft light grey studio
w = bpy.data.worlds.new("w"); sc.world = w; w.use_nodes = True
bg = w.node_tree.nodes["Background"]; bg.inputs["Color"].default_value = (0.7, 0.71, 0.73, 1); bg.inputs["Strength"].default_value = 0.35

def area(name, loc, target, size_m, energy, color=(1, 1, 1)):
    d = bpy.data.lights.new(name, 'AREA'); d.shape = 'RECTANGLE'; d.size = size_m; d.size_y = size_m * 0.7
    d.energy = energy; d.color = color
    o = bpy.data.objects.new(name, d); sc.collection.objects.link(o)
    o.location = loc
    o.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    return o
dv = Vector(S["dir"]).normalized()
side = Vector((-dv.y, dv.x, 0)).normalized()          # to the camera's right
dist_l = 1.3
tc = ctr
area("key", tc + (-side * 0.9 + dv * 0.6 + Vector((0, 0, 0.9))) * dist_l, tc, 1.4, 90)
area("fill", tc + (side * 1.2 + dv * 0.8 + Vector((0, 0, 0.4))) * dist_l, tc, 1.6, 40)
area("rim", tc + (-dv * 1.0 + side * 0.4 + Vector((0, 0, 0.8))) * dist_l, tc, 1.0, 70)
area("top", tc + Vector((0, 0, 1.6)), tc, 1.8, 50)

cam_d = bpy.data.cameras.new("cam"); cam_d.lens = S["lens"]; cam_d.sensor_width = 36
cam = bpy.data.objects.new("cam", cam_d); sc.collection.objects.link(cam); sc.camera = cam
sc.render.resolution_x = RESX; sc.render.resolution_y = int(RESX / S["aspect"])
cam_d.dof.use_dof = False

def fit(margin=S.get("margin", 0.035)):
    look_at = ctr.copy()
    best_shift = Vector((0, 0, 0))
    d = 1.5
    fo = [objs[n] for n in S.get("focus", ()) if n in objs] or vis
    pts = [o.matrix_world @ Vector(c) for o in fo if o.name != "floor" for c in o.bound_box]
    if S.get("focus"): look_at = sum(pts, Vector()) / len(pts)
    for it in range(40):
        cam.location = look_at + dv * d
        cam.rotation_euler = (look_at - cam.location).to_track_quat('-Z', 'Y').to_euler()
        bpy.context.view_layer.update()
        co = [world_to_camera_view(sc, cam, p) for p in pts]
        x0, x1 = min(c.x for c in co), max(c.x for c in co)
        y0, y1 = min(c.y for c in co), max(c.y for c in co)
        # re-centre via look_at shift in camera plane
        cx, cy = (x0 + x1) / 2 - 0.5, (y0 + y1) / 2 - 0.5
        mat3 = cam.matrix_world.to_3x3()
        wm = d * cam_d.sensor_width / cam_d.lens; hm = wm * sc.render.resolution_y / sc.render.resolution_x
        look_at += mat3 @ Vector((cx * wm, cy * hm, 0))
        span = max((x1 - x0) / (1 - 2 * margin), (y1 - y0) / (1 - 2 * margin))
        d *= span ** 0.9 if abs(span - 1) > 0.002 else 1
    return
if shot == "screen":   # straight-on orthographic check of the display
    cam_d.type = 'ORTHO'; cam_d.ortho_scale = ui_wh[0] * 1.5
    sc.render.resolution_y = int(RESX / S["aspect"])
    cam.matrix_world = Matrix(((ui_r.x, ui_u.x, ui_n_.x, ui_c.x + ui_n_.x * 0.5), (ui_r.y, ui_u.y, ui_n_.y, ui_c.y + ui_n_.y * 0.5), (ui_r.z, ui_u.z, ui_n_.z, ui_c.z + ui_n_.z * 0.5), (0, 0, 0, 1)))
else:
    fit()

# ---------------------------------------------------------------- render
sc.render.engine = 'CYCLES'
cy = sc.cycles
cy.samples = SAMPLES; cy.use_denoising = True; cy.denoiser = 'OPENIMAGEDENOISE'
cy.max_bounces = 6; cy.glossy_bounces = 4; cy.diffuse_bounces = 3; cy.transmission_bounces = 2
cy.sample_clamp_indirect = 8
prefs = bpy.context.preferences.addons['cycles'].preferences
dev = "CPU"
if os.environ.get("CPU_ONLY"):   # leave the GPU alone (the owner games on this PC)
    sc.render.threads_mode = 'FIXED'; sc.render.threads = int(os.environ.get("THREADS", 2))
for t in (() if os.environ.get("CPU_ONLY") else ("OPTIX", "CUDA")):
    try:
        prefs.compute_device_type = t; prefs.refresh_devices()
        gpus = [d for d in prefs.get_devices_for_type(t) if d.type != 'CPU']
        if gpus:
            for d in prefs.devices: d.use = (d.type != 'CPU')
            cy.device = 'GPU'; dev = f"{t} {gpus[0].name}"; break
    except Exception as e:
        print("dev fail", t, e)
sc.view_settings.view_transform = os.environ.get('VT', 'AgX'); sc.view_settings.look = os.environ.get('LOOK', 'None')
sc.view_settings.exposure = float(os.environ.get("EXPOSURE", 0.0))
sc.render.image_settings.file_format = 'PNG'; sc.render.image_settings.color_depth = '8'
sc.render.image_settings.compression = 90
sc.render.filepath = OUT
t0 = time.time()
bpy.ops.render.render(write_still=True)
print(f"RENDERED {shot} device={dev} time={time.time()-t0:.1f}s -> {OUT}")
try:   # smaller file, same pixels
    from PIL import Image
    Image.open(OUT).convert("RGB").save(OUT, optimize=True)
except Exception as e:
    print("png optimize skipped:", e)
print("size KB", os.path.getsize(OUT) // 1024)
