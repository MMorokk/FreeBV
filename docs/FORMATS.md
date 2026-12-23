# Supported file formats

FreeBV recognises a file by what is inside it, not by its extension, because
several formats share `.brd` and `.cad`. If a file does not open, please
[open an issue](https://github.com/MMorokk/FreeBV/issues) saying which
program made it (but don't attach files you are not allowed to share).

| Format | Extension | Notes |
|---|---|---|
| Testlink BRD, plain and encoded | `.brd` | |
| Testlink BRD2 (`BRDOUT:`) | `.brd` | |
| Honhan BDV | `.bdv` | needs real samples to confirm |
| The same, as loose `format.asc`, `pins.asc`, `nails.asc` files | `.asc` | open any one of them; FreeBV reads the others from the same folder |
| Boardview Raw 1 and 3 | `.bvr` | FreeBV can also save BVR3 |
| GenCAD 1.4 | `.cad`, `.gcd` | outline, parts, pins, nets, values |
| ASUS FZ | `.fz` | encrypted files need a key you supply, see the [user guide](USER_GUIDE.md#opening-files) |
| ASUS CAE | `.cae` | the FZ layout with its own key, which you supply |
| KiCad board (KiCad 4 and later) | `.kicad_pcb` | pad shapes, vias, silkscreen, outline |
| Eagle board, XML (Eagle 6 and later) and binary (Eagle 3 to 5) | `.brd` | pad shapes, vias, silkscreen, outline |
| PADS PowerPCB / Layout ASCII | `.asc` | pad shapes, vias, part outlines, board outline |
| HyperLynx BoardSim | `.hyp` | pad shapes, vias, outline; lists only connected pins |
| IPC-2581 (B and C), plain or zipped | `.xml`, `.cvg`, `.zip` | pad shapes, vias, silkscreen, outline |
| Allegro board (saved by Allegro 16.0 and later) | `.brd` | pad shapes, copper tracks and pours, vias (blind and buried too), part values, silkscreen, outline; checked on boards from 16.6 to 19, so please report others that do not open; for older files, open and save them again in Allegro 16 or later |
| Allegro ASCII extract (including Fabmaster style) | `.alg`, `.txt` | pad shapes, vias, silkscreen, outline |
| Altium Designer board (Altium Designer 6 and later) | `.PcbDoc` | pad shapes, copper tracks and pours, vias, silkscreen, outline with cutouts; internal plane layers are not drawn, because the file only says where they have no copper |
| EasyEDA Pro project | `.epro` | pad shapes, vias, silkscreen, outline; first board of the project |
| XZZ PCB | `.pcb` | needs a key you supply, see the [user guide](USER_GUIDE.md#opening-files); pad shapes, vias, test pads, copper tracks, silkscreen, outline, diode readings and extra part values from the plain-text tail (`=342=U1(A29)` lines and its JSON section; readings that match no part or pin are skipped); the file draws both board sides next to each other: FreeBV folds them into top and bottom when outlines, vias or pin order show how they fit, and otherwise shows them as drawn; folding is written from public notes and tested only on made-up files so far |
| Teboview (Tebo-ICT view) | `.tvw` | pad shapes, copper tracks on every layer, vias, routed outline, part values; written from public notes and tested only on made-up files so far, so please report files that do not open |
| CST | `.cst` | parts, pins, nets and test points; no outline in the file, so one is drawn around the pins; written from OpenBoardView's reader and tested only on made-up files |
| PDF | `.pdf` | schematics and drawings, linked to the open board |

## Converting

The command line can print a summary of a board, or convert any supported
board to BVR3:

```sh
freebv info board.brd
freebv convert board.cad board.bvr
```
