#!/bin/bash
# Writes the FORZAMP_* settings (.env.example) to server.toml, then runs the server. Every other
# setting of that file is the owner's and stays. With arguments, runs them instead.
set -euo pipefail

if [ $# -gt 0 ]; then
  exec "$@"
fi

fail() {
  printf 'forzamp: %s\n' "$*" >&2
  exit 2
}

ip=${FORZAMP_PUBLIC_IP:-}
[ -n "$ip" ] || fail "set FORZAMP_PUBLIC_IP to the address players reach this machine at"
# The game takes an address, not a name.
[[ $ip =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || fail "FORZAMP_PUBLIC_IP must be an IPv4 address, like 203.0.113.7"

endpoint=${FORZAMP_ENDPOINT:-}
if [ -z "$endpoint" ]; then
  endpoint=http://$ip:8140
  [ -z "${FORZAMP_DOMAIN:-}" ] || endpoint=https://$FORZAMP_DOMAIN
fi

# Behind HTTPS on this machine, players' addresses come from the proxy. The header counts only
# from this machine itself.
client=peer
[[ $endpoint != https://* ]] || client=forwarded

case ${FORZAMP_ANNOUNCE:-false} in
  [Tt]rue) beholder=${FORZAMP_BEHOLDER:-https://beholder.anarqz.dev} ;;
  [Ff]alse) beholder= ;;
  *) fail "FORZAMP_ANNOUNCE must be true or false" ;;
esac

settings=(
  "public_address=$ip"
  "public_endpoint=$endpoint"
  "client_address=$client"
  "beholder_url=$beholder"
  "region=${FORZAMP_REGION:-}"
  "identity_url=${FORZAMP_IDENTITY:-}"
)
# Also changed from Infinity Launcher: left alone unless set here.
[ -z "${FORZAMP_NAME:-}" ] || settings+=("name=$FORZAMP_NAME")
[ -z "${FORZAMP_CAPACITY:-}" ] || settings+=("capacity=$FORZAMP_CAPACITY")
forzamp-server config "${settings[@]}" >/dev/null

games=()
for dir in "${FORZAMP_GAMES:-/games}"/*/; do
  game=$(basename "$dir")
  # An empty folder is a game this server does not have.
  if [ -n "$(ls -A "$dir" 2>/dev/null)" ]; then
    games+=(--game-dir "$game=${dir%/}")
  fi
done

# A restart asked from Infinity Launcher ends the server, and Docker starts it again (the server takes
# this variable as "a service manager runs me").
export INVOCATION_ID=${INVOCATION_ID:-container}
exec forzamp-server host "${games[@]}"
