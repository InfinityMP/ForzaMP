# tools/gamedata: the server's game data, rebuilt from your own install

The server compiles and ships with no file of the game. At start it reads the tables it needs from
the directory the setting `FI_GAME_DATA_DIR` names, checks every file against that directory's
`manifest.json` and refuses to start, naming the file, when one is missing, changed or malformed.
You build the directory from your own copy of the game with the tools here; nothing of the game is
distributed with the server.

## Layout

```text
<FI_GAME_DATA_DIR>/
  manifest.json                 {"format": "fi-gamedata/1", "files": {"<name>": "<sha256>", ...}}
  fh2/xtsw-schema.json          Forza Horizon 2's web-service schema (types, methods, capacities)
  fh2/catalog.json              cars, classes, race buckets, tracks, perk costs
  fh2/parts.json                the parts shop's list prices
  fh2/livery-shapes.json        the vinyl and decal ids a livery layer may name (ids only)
  fh2/packs.json                cars of installed car packs ({"cars": []} without packs)
  fh2/drivatars-builtin.json    the game's built-in drivatars' models (optional)
  fh2/car-names.json            car make and model display corrections, by car id
  fh2/card-ids.json             player card badge and title ids
  fh2/economy.json              level curve, skill tokens, tombola and per-race payout limits
  fh2/economy-settings.json     User.GetEconomySettings' values
  fh2/gate-confirmations.json   PI class bands
  fh2/gate-tables.json          traffic cars no player may drive; enforced stats-board maxima
  fh2/stats-boards-v2.json      stats boards' score types and maxima
  fh2/stats-extras.json         Statistics screen units and extras
  fh2/stats-layout.json         Statistics screen layout
  fh2/storefront-keywords.json  Storefront share keywords, in id order (never reorder)
  fh2/topspeed.tsv              per-car upgraded top-speed bounds
  fh3/game-settings.json        GameSettings.GetGameSettings' values (Forza Horizon 3)
  fh3/storefront-keywords.json  Forza Horizon 3's Storefront share keywords (FH2's list, same shape)
  fm5/xtsw-schema.json          Forza Motorsport 5's web-service schema
```

## Build without Python: `fi-world gamedata build`

The local server builds the same directory itself, in Rust (crate `fi-gamedata-build`, no Python,
no C), from the game install's `Mount` folder:

```sh
fi-world gamedata build --game fh2|fm5 --game-dir "<install>/Forza/ForzaHorizon2/Mount" --out <dir> \
    [--pt-br [<pt-BR stringtable zip>]] [--packs "<car packs>"]
```

`--game-dir` is the folder holding `forza_durango_release_final.exe` (the install's `Mount`, not
the Azimuth folder, which holds no game file). For `fh2` it reads the executable,
`media/stripped/gamedbRC.slt`, `media/stripped/stringtables/EN.zip` and, when present,
`media/drivatarglobalcache/DefaultCache.bin`; `--pt-br` adds the pt-BR
track names from the given zip, or, bare, from `media/stripped/stringtables/br.zip` of the same
folder; for `fm5` it reads the executable only. The files equal, byte for byte, what
`build.py --fh2 <Mount> [--pt-br <zip>] [--packs ...]` writes with the same inputs (for `fm5`:
`extract_schema.py`'s `fm5/xtsw-schema.json` and the published tables, which are compiled into
the binary). `fh2/drivatars-builtin.json` is the models of the
game's 125 built-in drivatars (the AI it races offline) read from `DefaultCache.bin` with their
skill and `wristbandLevel`, without their names or ids (`extract_drivatars.py` is the Python port,
byte-equal); the server serves them with generated names after the players' own
drivatars. Without that cache the build warns and writes no such table (and removes an older one). It is game data like the
catalog: it stays in `<out>` and is never published. An AppxManifest naming another game is
refused.
It also writes `.inputs.json` (the game, the builder version, the compiled tables' SHA-256 and
each input's size and SHA-256; a dot file, so not in the manifest) and does nothing when the folder
already holds a build from the same inputs. A car pack whose `mod.json` `games` leaves out `fh2` is
skipped with one stderr warning; `pack.game` is the cars' origin label from the pack id (FM6/FM5,
`""` when unknown), as in `extract_fh2_packs.py`. Exit 0 ready, 2 bad arguments, 5 failure (stderr names
the file).

## Build with Python

Python 3.11+; `pefile` for the schema extraction (`pip install pefile`).

```sh
python3 -I tools/gamedata/build.py --out /srv/gamedata --fh2 "<FH2 install>" \
    [--pt-br "<pt-BR stringtable zip>"] [--packs "<installed car packs>"] [--fm5-exe "<FM5 exe>"]
```

`build.py` runs, in order:

| File | Tool | Input |
|---|---|---|
| fh2/xtsw-schema.json | `extract_schema.py` | `<FH2>/forza_durango_release_final.exe` (unpacked PC executable) |
| fh2/catalog.json | `extract_fh2.py` | `<FH2>/media/stripped/gamedbRC.slt`, `stringtables/EN.zip` (+ `--pt-br`) |
| fh2/parts.json | `extract_fh2.py --parts` | `gamedbRC.slt` |
| fh2/livery-shapes.json | `extract_fh2.py --livery-shapes` | `gamedbRC.slt` |
| fh2/packs.json | `extract_fh2_packs.py` | each pack's `mod.json`, `database.json`, `strings.json` |
| fm5/xtsw-schema.json | `extract_schema.py` | Forza Motorsport 5's executable (only for `FI_GAMES` with `fm5`; without `--fm5-exe` it is not built) |

and then `manifest.py write <out>`. After editing any file by hand, run
`python3 -I tools/gamedata/manifest.py write <dir>` (`check` verifies it).

The FH2 catalog matches the official one byte for byte only with the install's pt-BR stringtable
(`--pt-br "<FH2>/media/stripped/stringtables/br.zip"`). Without `--packs`, `fh2/packs.json` is
`{"cars": []}`: a valid result for a server without car packs.

The other files are not files of an install: they are our own tables, read from the game's code
or traced while it ran (economy numbers of the game's code and tunables, PI bands, stats boards,
card ids, top speeds, the Statistics screen, the Storefront keywords, the economy settings, car
display names and the gate tables). The Storefront keywords are hand-picked, not extracted: no install holds the keyword
list, its ids or its buckets (the online service sent them), so `fh2/storefront-keywords.json` is
a chosen set of the share screen's texts (`Storefront.str`) with our own ids (position + 1, never
reordered) and buckets, and `fh3/storefront-keywords.json` is a byte copy of it (every text is in
Forza Horizon 3's `Storefront.str` too). A server whose FH3 folder lacks the file does not serve
FH3's `Storefront.GetFileKeywords`. They are published with
the server in the `gamedata/` folder next to `tools/`; `build.py` copies them into `<out>`, then
writes the manifest, or stops with the list of anything still missing.

Then run the server with `FI_GAME_DATA_DIR=<out>` (mount it read-only in a container).

## Tests

Synthetic input only:

```sh
python3 -I tools/gamedata/test_gamedata_tools.py
python3 -I tools/gamedata/test_extract_fh2_packs.py
```
