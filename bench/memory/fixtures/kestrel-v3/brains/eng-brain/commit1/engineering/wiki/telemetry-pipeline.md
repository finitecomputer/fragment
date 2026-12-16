---
title: Telemetry Pipeline
summary: Ingestion SLA, deduplication, and retention windows.
updated: 2026-10-05
---
# Telemetry Pipeline

- End-to-end ingest latency target: p99 < 2.5 seconds from Relay receipt to ClickHouse visibility.
- Deduplication window: 24 hours keyed on `(beacon_id, frame_seq)`.
- Retention:
  - Hot ClickHouse tables: **180 days** (standard), **365 days** (Enterprise Plus tier).
  - Cold Parquet archives: **7 years** (immutable, S3 Object Lock in compliance mode).
  - Raw diagnostic packet captures (`pcap`): **14 days**.
