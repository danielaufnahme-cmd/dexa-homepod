# Exploded "book" layout (exec'd by render.py with `objs` in scope).
# Pose open=180: both blocks lie flat, outer faces up, plate + boards on the table under the bowl-shaped shells.
# The shells (with whatever is mounted in them) are turned over so that their insides face up and moved to the right.
from mathutils import Matrix, Vector
def flip_move(names, yc, dx, dy=0.0, zc=31.0):
    M = Matrix.Translation(Vector((dx, yc + dy, zc)) * 0.001) @ Matrix.Rotation(math.pi, 4, 'X') @ Matrix.Translation(-Vector((0, yc, zc)) * 0.001)
    for n in names:
        if n in objs: objs[n].matrix_world = M @ objs[n].matrix_world
flip_move(["screen_shell_face", "screen_shell_body", "c_screen", "ui", "screen_clips", "c_camera", "c_radar", "c_buttons", "c_encoder", "c_pigtails", "hero_knob"], -77.6, 262.0, -14.0)
flip_move(["speaker_tub", "clamp_ring", "c_driver", "c_cells", "c_ip2326", "c_bms", "c_rocker"], 77.6, 262.0, 14.0)
# the cloth-covered grille panel lies face up beside the speaker tub
flip_move(["grille_panel", "feet"], 77.6, 500.0, 14.0)
# hinge hardware floats between the rows, near the plates
for n in ("rod", "knob", "washer"):
    if n in objs: objs[n].location.z += 0.0
# felt dots are left out of the exploded view
for n in ("dotsA", "dotsB"):
    if n in objs: objs[n].hide_render = True
