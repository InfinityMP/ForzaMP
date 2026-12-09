# fi-lobby: a ForzaMP node

`fi-lobby` is one ForzaMP server: profiles (gamertag + 6-digit PIN), presence, friends, its own
privacy policy and consent, abuse reports, seat sessions and the lobby routes. Every node keeps its
own registry; nothing official has to be online for players to play on it (LAN, an open port, or a
tunnel tool).

## Run it

```sh
fi-lobby            # same as `fi-lobby serve`
```

With no setting it serves plain HTTP on `0.0.0.0:8140` and keeps everything in `./fi-lobby-data`
(made 0700): `registry.sqlite` (0600), `pin-pepper.key`, `ip-hash.key` and `grant-signing.key`
(0600, made on the first start). Back up the directory as a whole: a registry without its
`pin-pepper.key` voids every PIN, and without `ip-hash.key` every ban, so a missing key next to an
existing registry refuses to start. The owner commands (`fi-lobby ban|unban|reset|reset-pin|reports|report`)
open the same registry and never create one.

Every setting is in `src/config.rs` (the table at its top). The ones an operator usually sets:

| Variable | Default | What |
| --- | --- | --- |
| `FI_LOBBY_DATA_DIR` | `fi-lobby-data` | the node's directory |
| `FI_LOBBY_BIND` | `0.0.0.0:8140` | listen address |
| `FI_LOBBY_NAME` | `ForzaMP` | the name players see |
| `FI_LOBBY_PUBLIC_ENDPOINT` | the address the player used | `status.lobbyEndpoint`; unset, the `Host` the launcher reached (LAN IP, tunnel name or public IP, with its port), never `0.0.0.0` |
| `FI_LOBBY_CLIENT_ADDRESS` | `peer` | where a player's address comes from (below) |
| `FI_LOBBY_TRUSTED_PROXIES` | `127.0.0.0/8,::1` | the proxies whose header is believed |
| `FI_LOBBY_MAX_CONNECTIONS` | `768` | open connections; keep it below the process's open-file limit (`ulimit -n`) |
| `FI_LOBBY_BEHOLDER_URL` | unset | announce the node to a server directory (optional) |

## Player addresses: LAN, port forward, tunnel

The node keys its abuse limits and IP bans by a keyed hash of each player's address, never the
address itself.

- **LAN or a port forward:** nothing to set. Each player is their own TCP peer.
- **A proxy or HTTP tunnel on the same machine that sets `X-Forwarded-For`** (nginx with
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, Caddy, ngrok and similar):
  `FI_LOBBY_CLIENT_ADDRESS=forwarded` and `FI_LOBBY_BIND=127.0.0.1:8140`, so nobody reaches the
  node around the proxy.
- **cloudflared:** `FI_LOBBY_CLIENT_ADDRESS=cf` (Cloudflare overwrites `CF-Connecting-IP`).
- **A proxy on another machine:** also list its address in `FI_LOBBY_TRUSTED_PROXIES`
  (addresses or CIDR prefixes, comma separated).
- **A tunnel that relays raw TCP and adds no header** (playit, SSH forwards, tools like Porthole
  in TCP mode), or `peer` behind any proxy: the node sees every player as the tunnel's one
  address. It works, but all players then share one set of limits: one player's wrong PINs can
  lock sign-in for everyone for an hour, the node accepts 5 registrations per hour in all, and
  `ban --with-ip-hash` bans everyone behind the tunnel. The node logs a warning the first time
  this happens. Do **not** use `cf` or `forwarded` with such a tunnel: it would pass each client's
  own header through, letting anyone pick a new address per request and escape every limit.

Headers are believed only from a peer in `FI_LOBBY_TRUSTED_PROXIES`; from anyone else the address
is the TCP peer.

## Connections

At most `FI_LOBBY_MAX_CONNECTIONS` open connections (past it new ones wait) and 64 per client
address (trusted proxies exempt). A request head must arrive within 30 s (an idle keep-alive
connection closes after 30 s) and a body within 15 s. Long-polls are not affected.
