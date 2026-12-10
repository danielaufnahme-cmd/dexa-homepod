#!/bin/bash
# Export every part/component as STL in its assembled position, for open=50 (tent), 0 (closed) and 180 (flat, inside view).
set -e
cd "$(dirname "$0")"
OUT=${OUT:-$HOME/.cache/dexa_work/render/stl}
SHELLS="screen_shell screen_plate screen_clips speaker_tub speaker_lid clamp_ring knob rod washer"
COMPS="screen pi nvme cooler header hat ports camera radar buck amp jack buttons encoder pigtails mic_tubes driver cells ip2326 bms rocker"
for o in ${ANGLES:-50 0 180}; do
  mkdir -p "$OUT/$o"
  for p in $SHELLS; do openscad -q -o "$OUT/$o/$p.stl" -D "only=\"$p\"" -D open=$o ../assembly.scad 2>/dev/null & done; wait
  for c in $COMPS; do openscad -q -o "$OUT/$o/c_$c.stl" -D 'only="__none"' -D "comp=\"$c\"" -D open=$o parts.scad 2>/dev/null & done; wait
done
ls "$OUT"/*/ | wc -l
