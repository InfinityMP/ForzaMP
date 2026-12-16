# fi-lobby: the seat API and the lobbies

The library behind `forzamp-server` ([`fi-node`](../node)) for everything that is not game data:
presences and game sessions, the queue, friends, lobbies, join requests and invites, abuse reports,
the server's own privacy policy, and its status. It reads no environment and no file but
`registry.sqlite`: the server passes it its settings (`config::Settings`) and keys (`config::Keys`).

## Accounts

Players sign in with their account at an Identity Provider (the Infinity network's by default). The
launcher brings a signed token, made for this one server's address; the server checks it with the
provider's public keys and keeps only the account id and gamertag (`routes/identity.rs`). A token is
taken for the server's `public_endpoint`, its `public_address`, the address its router gave it
(UPnP) and, from the server's own network, the address the connection came in at.

## Player addresses: LAN, port forward, tunnel

Abuse limits and IP bans go by a keyed hash of each player's address, never the address itself
(`client_address` and `trusted_proxies` in `server.toml`).

- **LAN or a port forward:** nothing to set. Each player is their own TCP peer.
- **A proxy or HTTP tunnel on the same machine that sets `X-Forwarded-For`** (nginx with
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, Caddy, ngrok and similar):
  `client_address = "forwarded"` and a loopback `bind`, so nobody reaches the server around the proxy.
- **cloudflared:** `client_address = "cf"` (Cloudflare overwrites `CF-Connecting-IP`).
- **A proxy on another machine:** also list its address in `trusted_proxies`.
- **A tunnel that relays raw TCP and adds no header**, or `peer` behind any proxy: the server sees
  every player as the tunnel's one address. It works, but all players then share one set of limits,
  and a ban with the IP hash bans everyone behind the tunnel. The server logs a warning the first
  time this happens. Do **not** use `cf` or `forwarded` with such a tunnel: it would pass each
  client's own header through, letting anyone pick a new address per request.

Headers are believed only from a trusted proxy; from anyone else the address is the TCP peer.

## Connections

Open connections are capped in total (past it new ones wait) and at 64 per client address (trusted
proxies exempt). A request head must arrive within 30 s (an idle keep-alive connection closes after
30 s) and a body within 15 s. Long-polls are not affected.
