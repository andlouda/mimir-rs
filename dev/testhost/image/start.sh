#!/bin/sh
# Takes the keys and the password that run.sh hands in (/state, read-only)
# and starts the SSH server in the foreground.
set -eu
install -m 600 -o root -g root /state/ssh_host_ed25519_key /etc/ssh/ssh_host_ed25519_key
install -m 644 -o root -g root /state/ssh_host_ed25519_key.pub /etc/ssh/ssh_host_ed25519_key.pub
install -d -m 700 -o mimir -g mimir /home/mimir/.ssh
install -m 600 -o mimir -g mimir /state/client_ed25519.pub /home/mimir/.ssh/authorized_keys
printf 'mimir:%s\n' "$(cat /state/password)" | chpasswd
exec /usr/sbin/sshd -D -e
