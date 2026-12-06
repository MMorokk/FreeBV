# Notes, readings and devices: data format (v2)

FreeBV and FreeBV_SRV share one set of records, defined in the
`freebv-proto` crate. This page describes their JSON form, so other tools
can read and write them too.

## Ids

| Id | Form | Used for |
|---|---|---|
| `Id` | ULID, 26 Crockford base32 characters (`01JE5K…`) | notes, readings, reading sets, devices |
| `BlobId` | BLAKE3-256 of the file's original bytes, 64 lower-case hex digits | boardviews, PDFs, photos |

Ids are made where the record is made (offline is fine) and never change.
A `BlobId` in any other spelling (upper case, other length) is refused.

## Record metadata

Every record carries, flattened into its JSON object:

```json
"author": "…",          // omitted for the local user
"created_ms": 1764892800000,
"updated_ms": 1764892800000,
"deleted_ms": 1764892900000  // only when deleted
```

Deleting keeps the record as a tombstone. Two copies are merged record by
record: the later `updated_ms` wins; on a tie a tombstone wins, then the
larger JSON form. Merging is order independent and repeatable.

## Targets

```json
{"kind":"part","part":"U7"}
{"kind":"pin","part":"U7","pin":"A1"}
{"kind":"net","net":"PP3V3_S5"}
{"kind":"board"}
{"kind":"pdf","doc":"<BlobId>","page":30,"rect":{"x0":2500,"y0":1000,"x1":5000,"y1":9000}}
```

PDF rectangles are in ten-thousandths of the page width and height from
the top-left corner. Pages count from 0.

## Notes

```json
{"id":"01J…","target":{…},"text":"Reflowed #reflowed","tags":["reflowed"],
 "photos":[{"blob":"<BlobId>","name":"u7.jpg"}], …meta}
```

Text is at most 64 KiB. `tags` are the `#tags` in the text, lower case.

`ext` (optional, left out when empty) holds data that extensions keep on
a note: an object whose keys are `plugin:<plugin id>/<key>` (lower-case
ASCII, digits, `_`, `-`, `.`; keys may contain `/`) and whose values are
any JSON, at most 16 KiB in all. Readers keep keys they do not know.

## Readings and reading sets

```json
{"id":"01J…","name":"Known-good","kind":"reference","job":41, …meta}
{"id":"01J…","set":"<set id>","target":{…},"quantity":"diode","value":0.412,
 "state":"off","lead":"black-on-ground","meter":"UT61E","note":"",
 "source":"meter", …meta}
```

- `kind`: `reference` (a working board) or `repair`.
- `quantity`: `diode`, `voltage`, `resistance`, `capacitance`, `current`,
  `frequency`, `continuity`. Values are SI units (V, Ω, F, A, Hz).
  Open circuit is the string `"OL"`.
- `state`: `off`, `standby`, `on` or any other short text (`S3`).
- `lead`: only for diode readings; `red-on-ground` (default, omitted) or
  `black-on-ground`.
- Readings compare when target, quantity, state and (for diode) lead match.
  Within 10% is good, 10 to 30% is off, more (or one side open) is bad.

## Devices

```json
{"id":"01J…","name":"MacBook Pro 13\" A2338","brand":"Apple","model":"A2338",
 "board_number":"820-02020","tags":["m1"],
 "files":[{"blob":"<BlobId>","name":"820-02020.brd","size":812345,
           "kind":"boardview","licence":"unknown","label":"rev 3"}], …meta}
```

`kind`: `boardview`, `schematic`, `boardview-pdf`, `datasheet`, `photo`,
`other`. `licence`: `CC0-1.0`, `CC-BY-4.0`, `CC-BY-SA-4.0`,
`open-hardware`, `own-work`, `proprietary`, `unknown`.

## Board records

The notes and readings of one boardview travel together:

```json
{"board":"<BlobId>","notes":[…],"sets":[…],"readings":[…]}
```

## .fbvpack

A tar archive compressed with zstd. Entries, in order:

1. `manifest.json`: `{"format":"fbvpack","version":1,"created_ms":…,
   "app":"FreeBV 0.1.0","device":{…}|absent,"files":[{"blob","name","size","kind"}],
   "boards":["<BlobId>",…]}`
2. `records/<BlobId>.json`: board records for each listed board.
3. `files/<BlobId>`: the bytes of each listed file.

Readers accept only these names and plain files, never use names from the
archive as paths, cap every size (manifest 4 MiB, records 64 MiB, a file
2 GiB, all together 8 GiB), and check every file's hash.

## Local storage

The app keeps one state file per board in its data folder:
`boards/<BlobId>.json` holds the view, the board records, the active and
reference reading sets and the context for new readings. Format 1 files
(`boards/<16 hex>.json`, keyed by file name and size) are migrated on first
load and kept as `.v1.json.bak`.
