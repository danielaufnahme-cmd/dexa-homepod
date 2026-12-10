# Build out2/fold_assembly.FCStd from the assembled-position STLs (open = 50°).
# Run: freecad /abs/path/cad2/freecad_assembly.py
import os
import FreeCAD
import Mesh

base = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "out2", "assembled")
parts = [  # name, file, colour
    ("ScreenShell", "screen_shell.stl", (0.17, 0.18, 0.19)),
    ("ScreenPlate", "screen_plate.stl", (0.13, 0.13, 0.15)),
    ("SpeakerTub",  "speaker_tub.stl",  (0.23, 0.25, 0.27)),
    ("SpeakerLid",  "speaker_lid.stl",  (0.13, 0.13, 0.15)),
    ("ScreenClips", "screen_clips.stl", (0.85, 0.64, 0.25)),
    ("ClampRing",   "clamp_ring.stl",   (0.53, 0.53, 0.53)),
    ("Washer",      "washer.stl",       (0.85, 0.64, 0.25)),
    ("Knob",        "knob.stl",         (0.85, 0.64, 0.25)),
    ("M4Rod",       "rod.stl",          (0.79, 0.80, 0.82)),
]
doc = FreeCAD.newDocument("Fold")
for name, fn, col in parts:
    obj = doc.addObject("Mesh::Feature", name)
    obj.Mesh = Mesh.Mesh(os.path.join(base, fn))
    if FreeCAD.GuiUp:
        obj.ViewObject.ShapeColor = col
doc.recompute()
out = os.path.abspath(os.path.join(base, "..", "fold_assembly.FCStd"))
doc.saveAs(out)
print("saved", out)
if FreeCAD.GuiUp:
    import FreeCADGui
    FreeCADGui.activeDocument().activeView().viewIsometric()
    FreeCADGui.SendMsgToActiveView("ViewFit")
