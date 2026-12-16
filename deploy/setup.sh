#!/bin/bash
# Sets up, changes or updates a ForzaMP server on a Linux machine, with Docker.
#
#   curl -fsSL https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/deploy/setup.sh | sudo bash
#   curl -fsSL https://raw.githubusercontent.com/InfinityMP/ForzaMP/main/deploy/setup.sh | sudo bash -s -- --name "Friday drive" --public --region eu-west
#
# It installs Docker when there is none (Docker's own script, get.docker.com), writes
# /opt/forzamp/{compose.yaml,.env}, opens the ports in ufw when ufw is on, and starts the server.
# Run it again to change a setting or to update: what you do not name stays. See HOSTING.md.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: setup.sh [options]
  --name NAME         the server's name: letters, digits, spaces and _ . - (up to 48)
  --capacity N        players at once, 1-1000; the rest wait in a queue
  --public            list it in the public server directory
  --private           do not list it (players add your address)
  --region TAG        a short tag for the directory, e.g. sa-east, us-east, eu-west
  --public-ip IP      the IPv4 address players reach this machine at, when it is not found right
  --domain NAME       HTTPS for this name; its DNS must point here already
  --no-domain         back to http://
  --version X.Y.Z     a given release, or "latest"
  --dir FOLDER        where its files go (default /opt/forzamp)
  --yes               ask nothing
EOF
}

say() { printf '\033[1;36m==\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }

# The whole script is read before any of it runs: a download cut short does nothing.
main() {
  local source=${FORZAMP_SOURCE:-https://raw.githubusercontent.com/InfinityMP/ForzaMP/main}
  local dir=/opt/forzamp yes='' name='' capacity='' announce='' region='' ip='' domain='' no_domain='' version=''

  while [ $# -gt 0 ]; do
    case $1 in
      --public) announce=true; shift; continue ;;
      --private) announce=false; shift; continue ;;
      --no-domain) no_domain=1; shift; continue ;;
      --yes) yes=1; shift; continue ;;
      -h|--help) usage; exit 0 ;;
    esac
    [ $# -ge 2 ] || { usage >&2; die "$1: unknown, or it needs a value"; }
    case $1 in
      --name) name=$2 ;;
      --capacity) capacity=$2 ;;
      --region) region=$2 ;;
      --public-ip) ip=$2 ;;
      --domain) domain=$2 ;;
      --version) version=$2 ;;
      --dir) dir=$2 ;;
      *) usage >&2; die "unknown option $1" ;;
    esac
    shift 2
  done

  [ "$(uname -s)" = Linux ] || die "this sets up a Linux machine"
  [ "$(id -u)" -eq 0 ] || die "run it as root: curl -fsSL ... | sudo bash"
  case $(uname -m) in x86_64|aarch64) ;; *) die "only x86-64 and 64-bit ARM machines" ;; esac
  command -v curl >/dev/null || die "curl is needed"

  local env=$dir/.env new=''
  [ -f "$env" ] || new=1
  if [ -n "$new" ] && [ -z "$yes" ] && { : </dev/tty; } 2>/dev/null; then
    [ -n "$name" ] || read -rp "Server name [ForzaMP]: " name </dev/tty
    if [ -z "$announce" ]; then
      read -rp "List it publicly, for anyone to join? [y/N] " announce </dev/tty
      case $announce in [Yy]*) announce=true ;; *) announce=false ;; esac
    fi
    if [ "$announce" = true ] && [ -z "$region" ]; then
      read -rp "Region tag (sa-east, us-east, eu-west...; may be empty): " region </dev/tty
    fi
  fi

  [[ -z $name || $name =~ ^[A-Za-z0-9_.-]([A-Za-z0-9\ _.-]{0,46}[A-Za-z0-9_.-])?$ ]] || die "--name: up to 48 letters, digits, spaces and _ . -"
  [[ $capacity =~ ^(1000|[1-9][0-9]{0,2})?$ ]] || die "--capacity: 1-1000"
  [[ $region =~ ^[A-Za-z0-9-]{0,16}$ ]] || die "--region: up to 16 letters, digits or -"
  [[ -z $domain || $domain =~ ^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$ ]] || die "--domain: a name like forza.example.net"
  [[ $version =~ ^[A-Za-z0-9.-]*$ ]] || die "--version: like 1.0.0"
    if [ -n "$new" ] && [ -z "$ip" ]; then
    ip=$(find_ip) || die "this machine's public address was not found: give it with --public-ip"
  fi
  [[ -z $ip || $ip =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "--public-ip: an IPv4 address"

  if ! command -v docker >/dev/null; then
    say "installing Docker"
    curl -fsSL https://get.docker.com | sh
  fi
  docker compose version >/dev/null 2>&1 || die "Docker has no Compose plugin: https://docs.docker.com/compose/install/linux/"

  say "files in $dir"
  mkdir -p "$dir"/games/{fh2,fm5,fh3}
  fetch "$source/compose.yaml" "$dir/compose.yaml"
  [ -z "$new" ] || fetch "$source/.env.example" "$env"
  [ -z "$ip" ] || put "$env" FORZAMP_PUBLIC_IP "$ip"
  [ -z "$name" ] || put "$env" FORZAMP_NAME "$name"
  [ -z "$capacity" ] || put "$env" FORZAMP_CAPACITY "$capacity"
  [ -z "$announce" ] || put "$env" FORZAMP_ANNOUNCE "$announce"
  [ -z "$region" ] || put "$env" FORZAMP_REGION "$region"
  # Empty means the latest.
  [ -z "$version" ] || put "$env" FORZAMP_VERSION "${version#latest}"
  if [ -n "$domain" ]; then
    put "$env" FORZAMP_DOMAIN "$domain"
    put "$env" COMPOSE_PROFILES https
  elif [ -n "$no_domain" ]; then
    # Compose leaves a container running when its profile is turned off.
    (cd "$dir" && docker compose --profile https rm -sf https) || true
    put "$env" FORZAMP_DOMAIN ''
    put "$env" COMPOSE_PROFILES ''
  fi
  domain=$(get "$env" FORZAMP_DOMAIN)
  ip=$(get "$env" FORZAMP_PUBLIC_IP)

  if command -v ufw >/dev/null && ufw status | grep -q '^Status: active'; then
    say "opening the ports in ufw"
    ufw allow 8140/udp >/dev/null
    ufw allow 8142/udp >/dev/null
    if [ -n "$domain" ]; then
      ufw allow 80/tcp >/dev/null
      ufw allow 443/tcp >/dev/null
      ufw delete allow 8140/tcp >/dev/null 2>&1 || true
    else
      ufw allow 8140/tcp >/dev/null
    fi
  fi

  say "starting the server"
  cd "$dir"
  docker compose pull -q
  docker compose up -d --remove-orphans

  local up='' i
  for ((i = 0; i < 30; i++)); do
    if curl -fs -m 3 -o /dev/null http://127.0.0.1:8140/seat/v1/status; then
      up=1
      break
    fi
    sleep 1
  done
  if [ -z "$up" ]; then
    docker compose logs --tail 20 server >&2
    die "the server did not start; its last lines are above"
  fi

  local address=http://$ip:8140 ports="TCP 8140, UDP 8140 and 8142"
  if [ -n "$domain" ]; then
    address=https://$domain
    ports="TCP 80 and 443, UDP 8140 and 8142"
  fi
  say "the server is up: $address"
  echo "   Open in your provider's firewall or on your router: $ports"
  if [ -z "$(find "$dir/games" -type f -print -quit)" ]; then
    warn "no game yet: copy the game's files to $dir/games (HOSTING.md, section 2), then: cd $dir && docker compose restart server"
  fi
  echo "   Logs: cd $dir && docker compose logs -f server"
}

# The address the default route leaves by, or what the internet sees when that one is private.
find_ip() {
  local at
  at=$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -1)
  if [[ -z $at || $at =~ ^(10\.|127\.|169\.254\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.) ]]; then
    at=$(curl -4 -fsS -m 10 https://api.ipify.org) || return 1
  fi
  [ -n "$at" ] && printf '%s' "$at"
}

# A download replaces the file whole, or not at all.
fetch() {
  curl -fsSL --retry 3 -o "$2.new" "$1" || { rm -f "$2.new"; die "download failed: $1"; }
  mv "$2.new" "$2"
}

# One KEY=value line of the settings file: replaced, or added.
put() {
  local file=$1 key=$2 value=$3 line found='' out=''
  while IFS= read -r line || [ -n "$line" ]; do
    if [[ $line == "$key="* ]]; then
      line=$key=$value
      found=1
    fi
    out+=$line$'\n'
  done <"$file"
  [ -n "$found" ] || out+=$key=$value$'\n'
  printf '%s' "$out" >"$file"
}

get() { sed -n "s/^$2=//p" "$1" | tail -1; }

main "$@"
