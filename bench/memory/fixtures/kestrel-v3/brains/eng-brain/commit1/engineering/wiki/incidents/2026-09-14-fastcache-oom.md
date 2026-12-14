---
title: "FastCache Memory Leak & Split-Brain Stale Shadows"
severity: P0
incident_lead: Devon Park
date: 2026-09-14
---
# Incident: FastCache Memory Leak & Split-Brain Stale Shadows (P0)

- **Incident Lead:** Devon Park
- **Date:** 2026-09-14

## Summary & Root Cause
FastCache's custom LRU evictor leaked 48 bytes per evicted device shadow key (`shadowEntry.evictRing`), OOM-killing 2 of 3 cache nodes during Redrock Mining's shift change and serving 4-hour-stale alarm thresholds. Under investigation with Valkey 8.0 evaluation.
