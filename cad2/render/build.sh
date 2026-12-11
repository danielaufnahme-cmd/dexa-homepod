#!/bin/bash
# v3: renders go to render/out_v3/ (never docs/images); CPU only on 2 cores at idle priority.
set -e
cd "$(dirname "$0")"
./export_parts.sh
for s in front back closed inside knob ports buttons; do
  CPU_ONLY=1 chrt -i 0 ionice -c3 taskset -c 22,23 blender -b -P render.py -- $s --samples ${SAMPLES:-64} --res ${RES:-1400} 2>&1 | grep -E "RENDERED|size KB|Error|Traceback"
done
