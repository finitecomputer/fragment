---
title: "ClickHouse Part Explosion on Backfill"
severity: P1
incident_lead: Devon Park
date: 2026-05-19
---
# Incident: ClickHouse Part Explosion on Backfill (P1)

- **Incident Lead:** Devon Park
- **Date:** 2026-05-19

## Summary & Root Cause
A customer bulk backfill inserted single-row batches instead of 10k-row blocks, triggering `Too many parts (300)` rejections for 28 minutes. Added mandatory micro-batching in `ingest-worker`.
