# (a): Cloudflare's managed image's exact source, by digest, plus a fresh 7 MB layer
FROM node:24.20.0-trixie-slim@sha256:a747ad80c8a161b650d79a6da9c422005b91148b18b8d2c669eb5a0b7c07e600
ARG ROUND=0
RUN mkdir -p /opt/probe && echo "$ROUND" > /opt/probe/round && head -c 7340032 /dev/urandom > /opt/probe/boot.bin
