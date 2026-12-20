# A small SSH host for trying Mimir against by hand: Debian 12 with sshd,
# bash and tmux, and one user. Started by dev/testhost/run.sh, which hands
# it its keys; the image itself holds no key and no password.
FROM debian:12
RUN apt-get update \
 && apt-get install -y --no-install-recommends openssh-server tmux procps less \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd \
 && rm -f /etc/ssh/ssh_host_*_key /etc/ssh/ssh_host_*_key.pub \
 && useradd --create-home --shell /bin/bash --uid 1000 mimir
COPY sshd_config /etc/ssh/sshd_config
COPY start.sh /usr/local/sbin/start.sh
RUN chmod 755 /usr/local/sbin/start.sh
EXPOSE 22
CMD ["/usr/local/sbin/start.sh"]
