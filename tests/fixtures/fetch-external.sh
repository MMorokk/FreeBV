#!/usr/bin/env sh
# Downloads the larger test boards listed under "External files" in SOURCES.md
# into ./external (git-ignored). Run from this folder.
set -eu
cd "$(dirname "$0")"
mkdir -p external
KICAD=https://gitlab.com/kicad/code/kicad/-/raw/5ab661991ce1/qa/data/pcbnew/plugins

fetch() { # url dest
  [ -f "external/$2" ] && { echo "have $2"; return; }
  echo "get  $2"
  curl -fsSL -o "external/$2.part" "$1" && mv "external/$2.part" "external/$2"
}

fetch "$KICAD/allegro/boards/BeagleBone-AI/BeagleBone-AI.brd" BeagleBone-AI.brd
fetch "$KICAD/allegro/boards/BeagleBone-AI/BeagleBone-AI.brd.alg" BeagleBone-AI.brd.alg
fetch "$KICAD/allegro/boards/CutiePi_V2_3_v166/CutiePi_V2_3.brd" CutiePi_V2_3.brd
fetch "$KICAD/allegro/boards/CutiePi_V2_3_v166/CutiePi_V2_3.brd.alg" CutiePi_V2_3.brd.alg
fetch "$KICAD/fabmaster/cds2f_only_2_comp.txt" cds2f_only_2_comp.txt
fetch "$KICAD/fabmaster/cds2f_padstack_test.txt" cds2f_padstack_test.txt
