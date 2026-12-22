# Hosting a ForzaMP server

A ForzaMP server is one program, `forzamp-server`. It serves every game, runs the public lobbies, and relays private
lobbies for players who can't connect to each other directly. Any Linux machine with Docker runs it, x86-64 or 64-bit
ARM: a small cloud VM, a home server, a NAS.

> There is no release yet: the Docker image comes with the first one. Until then, build the server yourself (section 6).

To host from your own Windows PC you don't need this guide: use Infinity Launcher's server page.

Two other services are involved:

- **The Identity Provider**, `https://id.anarqz.dev`, holds the players' Infinity accounts: gamertags and friends. It is
  open to community servers, so your players sign in with the account they already have. Your server never sees a
  password or a PIN.
- **The server directory**, `https://beholder.anarqz.dev`, is Infinity Launcher's server list. Being in it is your choice. A
  server that isn't listed works the same: players add its address.

## 1. Set it up

You need a Linux machine you can log in to as root, and its public IPv4 address. Run this on it:

    curl -fsSL https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/deploy/setup.sh | sudo bash

It asks for a name and whether to list the server, installs Docker if there is none, and starts the server from
`/opt/forzamp`. Without questions:

    curl -fsSL https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/deploy/setup.sh | sudo bash -s -- \
      --name "Friday drive" --public --region eu-west --capacity 24 --yes

`--help` lists every option. Run the script again to change one or to update; it replaces `compose.yaml`, so changes of
your own to that file go in a `compose.override.yaml` beside it.

**Or by hand**, with Docker and its Compose plugin installed:

    mkdir forzamp && cd forzamp
    curl -fsSLO https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/compose.yaml
    curl -fsSL -o .env https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/.env.example
    nano .env                         # FORZAMP_PUBLIC_IP, the name, the capacity
    mkdir -p games/fh2 games/fm5 games/fh3
    docker compose up -d

Docker Desktop on Windows and macOS doesn't work for this: the server has to see each player's real address.

**Open these ports** in your provider's firewall, or forward them on your router:

| Port | What |
| --- | --- |
| TCP 8140 | Infinity Launcher and the game's online services (with HTTPS: TCP 80 and 443 instead, section 3) |
| UDP 8140 | the lobbies |
| UDP 8142 | the relay for private lobbies |

On a home router with UPnP the server opens them itself. UDP 8141 is only for Infinity Launchers on the same network to find the
server: don't open it to the internet.

**Check that it's up:** `curl http://<your IP>:8140/seat/v1/status`.

## 2. The game's files

The server reads a few tables from your own copy of each game. Nothing of the games comes with ForzaMP, so until you add
them the server runs, but serves no game.

Copy these files from the game's `Mount` folder into `games/<game>/`, with the same folders inside (the setup script made
the empty folders in `/opt/forzamp/games`):

| Game | Folder | Files |
| --- | --- | --- |
| Forza Horizon 2 | `games/fh2/` | the five files below, and `media/drivatarglobalcache/DefaultCache.bin` (the built-in drivatars; optional) |
| Forza Motorsport 5 | `games/fm5/` | `AppxManifest.xml`, `forza_durango_release_final.exe` |
| Forza Horizon 3 | `games/fh3/` | the first four files below |

    AppxManifest.xml
    forza_durango_release_final.exe
    media/stripped/gamedbRC.slt
    media/stripped/stringtables/EN.zip
    media/stripped/stringtables/br.zip        (track names in Portuguese; optional)

Capital letters matter. For example, from the folder that holds `Mount` on your PC, for Forza Horizon 2:

    cd Mount
    tar cf fh2.tar AppxManifest.xml forza_durango_release_final.exe media/stripped/gamedbRC.slt media/stripped/stringtables/EN.zip media/stripped/stringtables/br.zip media/drivatarglobalcache/DefaultCache.bin
    scp fh2.tar root@<your IP>:/opt/forzamp/
    ssh root@<your IP> "tar xf /opt/forzamp/fh2.tar -C /opt/forzamp/games/fh2 && rm /opt/forzamp/fh2.tar"

Then, on the server:

    docker compose restart server
    docker compose logs --tail 30 server      # "Games served: fh2."

Leave the files there, and don't share them: they belong to the game.

## 3. A domain and HTTPS (recommended)

Over plain `http://`, the traffic between Infinity Launcher and your server can be read on the way. With a domain:

1. Create a DNS **A** record, such as `forza.example.net`, to the machine's public IPv4. At Cloudflare, choose **DNS
   only** (grey cloud).
2. Open TCP 80 and 443. TCP 8140 can be closed; **UDP 8140 and 8142 stay open**: that traffic goes straight to the IP.
3. Run the setup script with `--domain forza.example.net`. By hand: in `.env`, set `FORZAMP_DOMAIN=forza.example.net`
   and add a line `COMPOSE_PROFILES=https`, then `docker compose up -d`.

Caddy gets the certificate and renews it. Players use `https://forza.example.net`.

**Your own proxy or a Cloudflare tunnel**, on the same machine: leave `FORZAMP_DOMAIN` empty, set
`FORZAMP_ENDPOINT=https://forza.example.net`, and point the proxy at `http://127.0.0.1:8140`. It must send
`X-Forwarded-For` and `X-Forwarded-Proto` (tunnels, Caddy and Traefik do; nginx has to be told). For a proxy on another
machine, also set `trusted_proxies` (section 5) to its address.

## 4. Public or private

| Server | In `.env` | Players |
| --- | --- | --- |
| **Private** (the default) | `FORZAMP_ANNOUNCE=false` | add your address in Infinity Launcher |
| **Public** | `FORZAMP_ANNOUNCE=true`, and a `FORZAMP_REGION` such as `sa-east` | find it in Infinity Launcher's server list |

A listed server sends the directory its name, address, region, games and how many seats are taken: no player data.
Private lobbies run on the PC of the player who makes them; your server only connects the players, and relays those who
can't connect directly.

**Your players' data.** As the host you hold your players' gamertags, what they share in the games, and logs with
their IP addresses. Players see a default privacy policy; write your own in Markdown and put it in place with:

    docker compose cp privacy.md server:/var/lib/forzamp-server/privacy.md
    docker compose restart server

## 5. Day to day

All commands run in the folder with `compose.yaml` (`/opt/forzamp` with the setup script).

- **Change a setting:** edit `.env`, then `docker compose up -d`.
- **Other settings** (the number of lobbies, ports, UPnP) are in the server's `server.toml`. This shows them, and
  changes one; an empty value goes back to the default:

      docker compose exec server forzamp-server config
      docker compose exec server forzamp-server config max_lobbies=20
      docker compose restart server

  What `.env` sets is written again at every start.
- **Update:** run the setup script again, or `docker compose pull && docker compose up -d`. To stay on one release, set
  `FORZAMP_VERSION`.
- **Logs:** `docker compose logs -f server`. Docker keeps the last 30 MB.
- **Manage it from Infinity Launcher:** add the server by its address and its management token. Keep the token private:

      docker compose exec server cat /var/lib/forzamp-server/admin-token

- **Players, from the machine:**

      docker compose exec server forzamp-server admin kick <gamertag>
      docker compose exec server forzamp-server admin ban <gamertag>
      docker compose exec server forzamp-server admin reports

- **Back up**, safe while it runs. Keep the file private: it holds your players' data and your server's keys.

      docker compose exec server forzamp-server backup /var/lib/forzamp-server/copy.backup
      docker compose cp server:/var/lib/forzamp-server/copy.backup .
      docker compose exec server rm /var/lib/forzamp-server/copy.backup

- **Remove it:** `docker compose down` keeps the data; `docker compose down -v` deletes it too.

## 6. Without Docker: systemd

1. Build the program on the machine, or on one like it: `cargo build --release -p fi-node` makes
   `target/release/forzamp-server`.
2. Install it, with its own user:

       useradd --system --home-dir /var/lib/forzamp-server --shell /usr/sbin/nologin forzamp
       install -m 755 target/release/forzamp-server /usr/local/bin/
       install -m 644 deploy/systemd/forzamp-server.service /etc/systemd/system/
       install -d -o forzamp -g forzamp -m 700 /var/lib/forzamp-server

3. Give it its settings:

       sudo -u forzamp XDG_DATA_HOME=/var/lib forzamp-server config \
         name="Friday drive" public_address=203.0.113.7 public_endpoint=http://203.0.113.7:8140

   For the directory, add `beholder_url=https://beholder.anarqz.dev` and `region=eu-west`. Behind HTTPS on the same
   machine, use `public_endpoint=https://forza.example.net` and `client_address=forwarded`. Then name the folder with each game's
   files (section 2), which that user must be able to read, under `[games]` at the end of
   `/var/lib/forzamp-server/server.toml`: `fh2 = "/srv/forza/fh2"`.
4. Start it: `systemctl daemon-reload && systemctl enable --now forzamp-server`. Logs: `journalctl -u forzamp-server -f`.

Every `forzamp-server` command of section 5 works the same way, after `sudo -u forzamp XDG_DATA_HOME=/var/lib`.

## 7. When something is wrong

| Symptom | Check |
| --- | --- |
| The server stops right after starting | `docker compose logs server`: its last lines name the setting to fix |
| The status address doesn't answer from outside | TCP 8140 (or 80 and 443 with a domain) is closed in the firewall, or the DNS record doesn't point here yet |
| "No game data" in the logs, or a game missing from "Games served" | section 2: the line above names the missing file |
| Players sign in but can't join a lobby | UDP 8140 is closed, or `FORZAMP_PUBLIC_IP` isn't the address players reach |
| Some friends can't join a private lobby | UDP 8142 is closed |
| Not in the server list | the logs name the reason; a listed server needs a public IP |
| Anything else | open an issue with `docker compose logs --tail 200 server`, without the addresses of your players |
