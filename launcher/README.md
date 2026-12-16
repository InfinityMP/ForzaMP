# ForzaMP

A controller-first, game-agnostic launcher for community online play: sign in with
Discord (one Infinity account for every game of the network), pick a server, add friends, and play. Anyone can host a server;
public servers list themselves and the launcher shows the closest first.

Every game-specific part (finding the game, its version gates, how it starts, its own settings, the
hook that brings it online) lives behind a **game target** (`src/ForzaMP.Core/Targets`).
The first target is **Azimuth**.

> Status: milestone 1, the agnostic shell. Mods and the in-game camera are intentionally out for
> now; mods return in a new format later.

## Servers and your designs

Each server keeps its own players, friends and game data. Your own liveries come from your save, so you see them on
any server. On a server that never stored a design, other players see plain paint until its owner shares it there.

## Build and run

Windows x64, .NET SDK 10.0.401 (or a newer patch of that band).

```powershell
dotnet build ForzaMP.Launcher.sln
.\run.ps1                 # the real launcher
.\run.ps1 --demo          # the demo launcher (no game, no server): every screen with sample data
```

`publish.ps1` makes the self-contained release (`forzamp.exe` and `updater.exe`).

## Portable

ForzaMP keeps everything beside `forzamp.exe`, as MKWMP does: `client.toml` (settings), `logs\`, `cache\`, `downloads\`, a runtime it installs, and the update staging. Copy
the folder and the launcher comes along. The player's account is the one thing kept elsewhere: encrypted in
`%APPDATA%\Infinity`, where the other Infinity games find it too. The only other writes
outside the folder are ones the player asks for: "start with Windows" (the HKCU Run key) and a bug report
saved to the Desktop. Under Wine/Proton, the DLL overrides a game needs go into that prefix's registry.

## Layout

| Folder | What it is |
| --- | --- |
| `src/ForzaMP.Core` | Everything the launcher decides and does, without a window: settings (`client.toml`), servers and seats, the local API the in-game hook calls, the overlay bridge, updates, bug reports, and the game targets. |
| `src/ForzaMP.App` | The full-screen WPF shell (also runs under Wine/Proton on the Steam Deck). It only renders what Core decides. |
| `src/ForzaMP.Update`, `src/ForzaMP.Updater` | The self-update (nothing is signed or hashed): the plan, the swap and its rollback, and `updater.exe`. |

## License

Free software under the [GNU General Public License version 3](LICENSE), with the additional
attribution term stated in [NOTICE](NOTICE).

> Based on Infinity Launcher - https://github.com/anarqz/InfinityHorizon
