<p align="center"><img src=".github/logo.png" alt="ForzaMP" width="200"></p>

<h1 align="center"><img src=".github/wordmark.png" alt="ForzaMP" width="520"></h1>

ForzaMP brings back online play for Forza Horizon 2, Forza Motorsport 5 and Forza Horizon 3 on PC, running in Azimuth
on Windows and on Linux/Steam Deck (Proton). It is a mod: Infinity Launcher installs and starts it, and writes the
settings it needs (`data/forzamp/online.ini`). ForzaMP has no launcher of its own.

> **Status: in development.** There is no release yet.

You need your own copy of the game. Nothing of the games is distributed here.

| Folder | What |
| --- | --- |
| `server/` | `forzamp-server`: one program that serves every game and runs the lobbies |
| `engine/` | the lobby engine, linked into the server |
| `hook/` | the game hook (`winmm.dll`), one module per game |
| `overlay/` | the in-game overlay (`forzamp-overlay.dll`) |

| `gamedata/` | the server's own tables, and the tools that build the rest from your install |
| `tests/` | the server's tests |
| `deploy/` | the server's Docker image, setup script and systemd unit |

Some comments in the code name design documents (`docs/...`) that are not part of this repository.

## Host a server

Anyone can run a ForzaMP server, on a Linux machine with Docker: see [HOSTING.md](HOSTING.md).

## Build

Clone with `--recurse-submodules`.

- Server: `cargo build --release` (the Rust version is in `rust-toolchain.toml`).

- Hook: `hook/build.py`, with Zig 0.15.2.

## License

Each part carries its licence and notices: [LICENSE](LICENSE) and [NOTICE](NOTICE) for the server,
[hook](hook/NOTICE.md) and [overlay](overlay/NOTICE).

> Based on Infinity Launcher - https://github.com/anarqz/InfinityHorizon

ForzaMP is a fan project. It is not affiliated with or endorsed by Microsoft, Turn 10 Studios or Playground Games.