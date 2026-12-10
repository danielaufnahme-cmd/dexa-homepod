#!/bin/bash
set -e
cd "$(dirname "$0")"
./export_parts.sh
for s in front back closed inside; do blender -b -P render.py -- $s 2>&1 | grep -E "RENDERED|size KB|Error|Traceback"; done
