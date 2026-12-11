#!/bin/bash
# Export every part/component as STL in its assembled position, for open=50 (tent), 0 (closed) and 180 (flat, inside view).
set -e
RUN=${RUN:-chrt -i 0 ionice -c3 taskset -c 22,23}
cd "$(dirname "$0")"
# v3: at most 2 openscad jobs at a time, idle priority on 2 cores (the owner games on this PC)
n=0
job() { $RUN openscad -q "$@" 2>/dev/null & n=$((n + 1)); if [ $n -ge 2 ]; then wait -n || true; n=$((n - 1)); fi; }
OUT=${OUT:-$HOME/.cache/dexa_work/render/stl_v3}
SHELLS="screen_shell_face screen_shell_body screen_plate screen_clips speaker_tub speaker_lid grille_panel clamp_ring knob rod_cap rod washer hero_knob dotsA dotsB feet"
COMPS="screen pi nvme cooler header hat ports camera radar buck amp jack buttons encoder pigtails mic_tubes driver cells ip2326 bms rocker"
for o in ${ANGLES:-50 0 180}; do
  mkdir -p "$OUT/$o"
  for p in $SHELLS; do job -o "$OUT/$o/$p.stl" -D "only=\"$p\"" -D open=$o ../assembly.scad; done
  for c in $COMPS; do job -o "$OUT/$o/c_$c.stl" -D 'only="__none"' -D "comp=\"$c\"" -D open=$o parts.scad; done
  wait
done
ls "$OUT"/*/ | wc -l
