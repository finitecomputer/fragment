# syntax=docker/dockerfile:1.7
# Hosted read-only Signal linked-device reader for Finite (`signal-chute`).
# Runs signal-cli 0.14.11 (Temurin 25 JRE with bounded heap) + qrencode +
# a tiny zero-dependency Node HTTP daemon on port 8080.
# Strictly read-only: exposes no Signal send/reply/reaction-send capability.

FROM eclipse-temurin:25-jre-noble@sha256:22979b66470fe2b26bfe2716793388ddcc131cc6965772f1d0383c8154138fdd

RUN apt-get -o Acquire::Retries=3 update \
 && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 install -y --no-install-recommends \
      ca-certificates curl qrencode nodejs sqlite3 tar gzip \
 && rm -rf /var/lib/apt/lists/*

ADD --checksum=sha256:8653c5eb2b6ca7ba7561a198142b5534b7aa082460e4080afa2968948d969c77 https://github.com/AsamK/signal-cli/releases/download/v0.14.11/signal-cli-0.14.11.tar.gz \
    /tmp/signal-cli.tar.gz

RUN tar -xzf /tmp/signal-cli.tar.gz -C /opt \
 && rm -f /tmp/signal-cli.tar.gz \
 && ln -s /opt/signal-cli-0.14.11/bin/signal-cli /usr/local/bin/signal-cli \
 && mkdir -p /data/signal-cli /opt/signal-reader \
 && JAVA_OPTS="-Xmx192m -XX:+UseSerialGC -XX:TieredStopAtLevel=1" /usr/local/bin/signal-cli --version

COPY images/signal-reader/server.mjs /opt/signal-reader/server.mjs

ENV SIGNAL_DATA_DIR=/data/signal-cli \
    SIGNAL_PORT=8080 \
    SIGNAL_EGRESS=http://signal.fragment.internal \
    JAVA_OPTS="-Xmx256m -XX:+UseSerialGC -XX:TieredStopAtLevel=1"

EXPOSE 8080
ENTRYPOINT ["node", "/opt/signal-reader/server.mjs"]
