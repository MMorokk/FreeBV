# Test fixtures

Sample board files for testing FreeBV's parsers. Every file here comes from an
open hardware project or an open source test suite, with a licence that allows
redistribution. Nothing here is a leaked or proprietary vendor boardview.

These files are **test data only**. They are not part of the FreeBV program and
keep their original licences, listed below. Where a licence asks for
attribution, the project, author and source link are given in the table.

`sha256sum -c SHA256SUMS` (run from this folder) checks that nothing changed.

Larger or less clearly licensed samples are not committed. `fetch-external.sh`
downloads them into `external/` (git-ignored) for local testing.

## Committed files

| File | Format | Project and source | Licence |
|---|---|---|---|
| `brd/whitequark-example.brd` | Test_Link BRD (text), with nails | kicad-boardview example, https://github.com/whitequark/kicad-boardview (`example/example.brd` @ da2479338c33) | 0BSD |
| `brd/mlab-ALTIMET02.brd` | Test_Link BRD (small) | MLAB ALTIMET02, https://github.com/mlab-modules/ALTIMET02 (`doc/gen/ALTIMET02.brd` @ 86c25ce2cb19) | GPL-3.0 |
| `brd/mlab-ALTIMET02-schematic.pdf` | PDF schematic for the board above | same repo, `doc/gen/ALTIMET02-schematic.pdf` | GPL-3.0 |
| `brd/thunderfly-TFRPM01.brd` | Test_Link BRD (small) | ThunderFly TFRPM01, https://github.com/ThunderFly-aerospace/TFRPM01 (`doc/gen/TFRPM01.brd` @ 9b43246448d8) | GPL-3.0 |
| `bvr/whitequark-example.bvr` | BVR (BVRAW_FORMAT_3), same board as `whitequark-example.brd` | https://github.com/whitequark/kicad-boardview (`example/example.bvr`) | 0BSD |
| `bvr/arduino-uno-r3.bvr` | BVR (BVRAW_FORMAT_3), through-hole parts | KiCad-Arduino-Boards by sabogalc, https://github.com/sabogalc/KiCad-Arduino-Boards (`Boardview Files/Uno/R3/Arduino UNO.bvr` @ 0a25ca25953e). KiCad redraw of the Arduino Uno R3 reference design | WTFPL (repo); Arduino reference design is CC-BY-SA |
| `bvr/arduino-nano.bvr` | BVR (BVRAW_FORMAT_3) | same repo, `Boardview Files/Nano/Arduino Nano.bvr` | WTFPL (repo); Arduino reference design is CC-BY-SA |
| `gencad/stackchan-m5-pantilt.cad` | GenCAD 1.4 (KiCad 5 export) | Stack-chan, https://github.com/stack-chan/stack-chan (`schematics/m5-pantilt/m5-pantilt.cad` @ 48202f666bb2) | Apache-2.0 |
| `gencad/stackchan-m5-pantilt-schematic.pdf` | PDF schematic for the board above | same repo, `schematics/m5-pantilt/m5-pantilt.pdf` | Apache-2.0 |
| `gencad/meadow-f7-micro.cad` | GenCAD 1.4 (KiCad 6 export), 4+ layers | Wilderness Labs Meadow F7 Micro, https://github.com/WildernessLabs/PCA_Meadow_F7_Feather (`Assembly/PCA_Meadow_F7_Micro_genCad_v2D.cad` @ 8d7acc288975) | Apache-2.0 |
| `gencad/hexberry-v-20q100.cad` | GenCAD 1.4 (KiCad 8 export) | HEXBERRY-V-20Q100, https://github.com/logitiles/HEXBERRY-V-20Q100-0.91 (`IPC-2581 e GENCAD/HEXBERRY-V-20Q100.cad` @ 663c4fa975ef) | CERN-OHL-S-2.0 |
| `gencad/flypi.cad` | GenCAD 1.4 (KiCad 4 export, older dialect) | FlyPi, https://github.com/amchagas/Flypi (`PCB/flypi_pcb_kicad/flypi.cad` @ ed854abd75b9) | GPL-2.0 |
| `kicad/whitequark-example.kicad_pcb` | KiCad board, source of the whitequark BRD and BVR | https://github.com/whitequark/kicad-boardview (`example/example.kicad_pcb`) | 0BSD |
| `kicad/stackchan-m5-pantilt.kicad_pcb` | KiCad board, source of the Stack-chan GenCAD | Stack-chan repo, `schematics/m5-pantilt/m5-pantilt.kicad_pcb` | Apache-2.0 |
| `kicad/meadow-f7-micro.kicad_pcb` | KiCad board, same design as the Meadow GenCAD (revision may differ) | Meadow repo, `PCA_Meadow_F7_Micro.kicad_pcb` | Apache-2.0 |
| `pads-asc/ClaySight_MK1.asc` | PADS PowerPCB ASCII v10.0 | ClaySight, via KiCad QA data, https://gitlab.com/kicad/code/kicad (`qa/data/pcbnew/plugins/pads/ClaySight_MK1/` @ 5ab661991ce1) | MIT (John Simonis, John LaRocco, Qudsia Tahmina) |
| `pads-asc/LCORE_2.asc` | PADS PowerPCB ASCII v2005.0 | LCORE_2, via KiCad QA data (`qa/data/pcbnew/plugins/pads/LCORE_2/`) | CERN-OHL-W-2.0 |
| `pads-asc/TMS1mmX19.asc` | PADS PowerPCB ASCII v9.5 | TMS1mmX19 by Yuan Mei, via KiCad QA data (`qa/data/pcbnew/plugins/pads/TMS1mmX19/`) | BSD-3-Clause |
| `allegro/OpenBreath_motor_encoder.brd` | Cadence Allegro binary .brd (v17.4) | Open Breath motor encoder, https://github.com/CombatCovid/Open_Breath, via KiCad QA data (`qa/data/pcbnew/plugins/allegro/boards/OpenBreath_encoder_v174/`) | CC0-1.0 |
| `allegro/qwicc_fpc_interposer.brd` | Cadence Allegro binary .brd (v18.1) | QWICC FPC interposer, https://github.com/xarxsm/qwicc_fpc_interposer, via KiCad QA data (`qa/data/pcbnew/plugins/allegro/boards/qwicc_fpc_interposer_v181/` @ 65514020bee6) | MIT |
| `altium/mini_backplane.PcbDoc` | Altium Designer board | White Rabbit switch low-jitter daughterboard mini backplane, via KiCad QA data (`qa/data/pcbnew/plugins/altium/wrs_low_jitter/` @ 65514020bee6) | CERN-OHL-1.2 (copy in `altium/mini_backplane-LICENSE.txt`) |
| `eagle/adafruit-aht20.brd` | Eagle XML .brd (v9.6.1) | Adafruit AHT20 breakout, via KiCad QA data (`qa/data/pcbnew/plugins/eagle/Adafruit-AHT20-PCB/`) | CC-BY-SA-3.0 (Adafruit Industries) |
| `eagle/blink1_b1a-binary-v5.brd` | Eagle binary .brd (pre-v6) | blink(1) by ThingM, https://github.com/todbot/blink1, via KiCad QA data (`qa/data/pcbnew/plugins/eagle_binary/blink1_b1a.brd`) | CC-BY-SA-3.0 |
| `easyeda-pro/yuzuki-chameleon.epro` | EasyEDA Pro project | Yuzuki Chameleon by YuzukiHD, https://github.com/YuzukiHD/YuzukiChameleon, via KiCad QA data (`qa/data/pcbnew/plugins/easyedapro/`) | CERN-OHL-S-2.0 |
| `hyperlynx/oshw-active-probe-input.hyp` | HyperLynx .hyp v2.14 (Altium export) | OSHW active probe by jmwilson, https://github.com/jmwilson/oshw-active-probe (`board/Probe-input.HYP` @ 2e700ca44e11) | CERN-OHL-S-2.0 |
| `hyperlynx/LCRDT-Tester.hyp` | HyperLynx .hyp v2.14 (KiCad export) | LCRDT-Tester by wodowiesel, https://github.com/wodowiesel/LCRDT-Tester (`PCB/export/LCRDT-Tester.hyp` @ 4e74a23ada97) | CC0-1.0 |
| `ipc2581/hexberry-v-20q100.zip` | IPC-2581 XML, zipped (11.8 MB unzipped) | HEXBERRY-V-20Q100 repo, `IPC-2581 e GENCAD/HEXBERRY-V-20Q100.zip` | CERN-OHL-S-2.0 |

Same board in several formats (useful for cross-checking parsers):

- whitequark example: `kicad_pcb`, `brd`, `bvr`
- Stack-chan m5-pantilt: `kicad_pcb`, GenCAD, PDF schematic
- Meadow F7 Micro: `kicad_pcb`, GenCAD
- HEXBERRY: GenCAD, IPC-2581

## External files (`fetch-external.sh`, not committed)

| File | Format | Why not committed | Source | Licence |
|---|---|---|---|---|
| `BeagleBone-AI.brd` + `.brd.alg` | Allegro binary + Allegro ASCII extract | 26 MB together | https://github.com/beagleboard/beaglebone-ai, via KiCad QA data | CC-BY-4.0 |
| `CutiePi_V2_3.brd` + `.brd.alg` | Allegro binary (v16.6) + extract | 9.7 MB together | https://github.com/cutiepi-io/cutiepi-board, via KiCad QA data | BSD-3-Clause |
| `cds2f_only_2_comp.txt`, `cds2f_padstack_test.txt` | Fabmaster (Allegro FATF extract) | KiCad QA data, original design and licence not stated | https://gitlab.com/kicad/code/kicad `qa/data/pcbnew/plugins/fabmaster/` | KiCad repo is GPL-3.0-or-later; origin unclear |

## Formats with no open sample yet

No openly licensed sample could be found for these. The files that circulate
online are leaked vendor boardviews, which must not go in this public repo.

- BDV (Honhan), ASUS FZ, Teboview TVW, GR, BV/BV3, XZZ `.pcb`, Samsung CAD, CST
- ODB++ and newer GenCAD/ODB++ exports: none found openly published, but
  KiCad 9's `kicad-cli pcb export odb` / `gencad` can generate them from the
  `kicad/` boards here. That is a good follow-up for CI.

For the closed formats, parser tests use small synthetic files written from
the public format notes (for example OpenBoardView's loaders and eagleview,
both MIT): see `xzz::synth`, `tvw::synth` and the `cst` tests in `freebv-formats`.
