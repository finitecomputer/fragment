---
title: Caching & Queues
summary: Ingestion queue and caching stack.
updated: 2026-09-20
---
# Caching & Queues

- **Telemetry Bus:** NATS JetStream (3-node cluster per region, R=3 replication).
- **Hot Lookup Caches in Production:** Valkey 8.0 (session & rate limits) and **FastCache** (custom Go proxy originally built for `device-shadow-svc`).
- **Rate Limiting:** Token bucket per API key stored in Valkey (`ratelimit:<org_id>`). Default partner API quota: 600 req/min burst, 300 req/min sustained.
