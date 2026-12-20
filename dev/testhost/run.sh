#!/usr/bin/env bash
# A small SSH host in a container, for trying Mimir against by hand: Debian
# 12 with sshd, bash and tmux, reachable only from this machine
# (127.0.0.1). Needs Docker and no sudo.
#
# Usage: dev/testhost/run.sh start|stop|status|remove
#
#   start   builds the image if needed, makes the keys and the password on
#           the first run (dev/testhost/state, not in git), starts the
#           container and says what to type into an SSH profile
#   stop    stops the container; `start` brings it back with the same keys
#   status  says whether it runs and tries a login
#   remove  removes the container and the image; the keys stay
#
# The container does not start by itself after a reboot.
set -eu

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
STATE="$HERE/state"
NAME=mimir-testhost
IMAGE=mimir-testhost:1
PORT="${MIMIR_TESTHOST_PORT:-2222}"

# A login that leaves the user's own SSH files alone: no configuration, and
# a list of known hosts of its own.
login() {
  ssh -F /dev/null -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes \
    -o UserKnownHostsFile="$STATE/known_hosts" -o StrictHostKeyChecking=yes \
    -o ConnectTimeout=5 -i "$STATE/client_ed25519" -p "$PORT" mimir@127.0.0.1 "$@"
}

how_to() {
  cat <<TEXT
The test host runs. For an SSH profile in Mimir:

  Host      127.0.0.1
  Port      $PORT
  User      mimir
  Key file  $STATE/client_ed25519
  Password  in $STATE/password (for a profile that asks for one)

Host key (ED25519), to compare with what ssh shows at the first connection:
  $(ssh-keygen -l -f "$STATE/ssh_host_ed25519_key.pub" | cut -d' ' -f2)
TEXT
}

case "${1:-}" in
  start)
    mkdir -p "$STATE"
    chmod 700 "$STATE"
    [ -e "$STATE/ssh_host_ed25519_key" ] ||
      ssh-keygen -q -t ed25519 -N '' -C mimir-testhost -f "$STATE/ssh_host_ed25519_key"
    [ -e "$STATE/client_ed25519" ] ||
      ssh-keygen -q -t ed25519 -N '' -C mimir-testhost-client -f "$STATE/client_ed25519"
    [ -e "$STATE/password" ] ||
      (umask 077 && head -c 15 /dev/urandom | base64 | tr '/+' 'ab' >"$STATE/password")
    printf '[127.0.0.1]:%s %s\n' "$PORT" "$(cut -d' ' -f1,2 "$STATE/ssh_host_ed25519_key.pub")" \
      >"$STATE/known_hosts"
    docker build -q -t "$IMAGE" "$HERE/image" >/dev/null
    # Only the container of this script, by its exact name.
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    # No limit on memory: the kernel of the Pi has none to offer (Docker
    # says so and drops it). The number of processes is what is held.
    docker run -d --name "$NAME" --hostname testhost \
      --cpus 2 --pids-limit 512 \
      -p "127.0.0.1:$PORT:22" -v "$STATE:/state:ro" "$IMAGE" >/dev/null
    for _ in $(seq 30); do
      login true 2>/dev/null && break
      sleep 0.5
    done
    login true || { echo "the test host does not take a login; see: docker logs $NAME" >&2; exit 1; }
    how_to
    ;;
  stop)
    docker stop "$NAME" >/dev/null && echo "stopped"
    ;;
  status)
    docker ps --filter "name=^${NAME}\$" --format '{{.Names}}: {{.Status}}, {{.Ports}}'
    login 'echo "login works: $(whoami)@$(hostname), $(tmux -V)"'
    ;;
  remove)
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker rmi "$IMAGE" >/dev/null 2>&1 || true
    echo "removed; the keys stay in $STATE"
    ;;
  *)
    sed -n '2,15p' "${BASH_SOURCE[0]}"
    exit 2
    ;;
esac
