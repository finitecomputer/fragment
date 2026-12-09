---
title: "Staging Write-Lock Contention Postmortem"
severity: P1
incident_lead: Devon Park
date: 2026-10-19
---
# Incident: Staging Write-Lock Contention Postmortem (P1)

- **Incident Lead:** Devon Park
- **Date:** 2026-10-19

## Summary & Root Cause
A schema migration passed canary soak in the prior staging setup without errors, then triggered ClickHouse write-lock contention on `us-central-1` production because high cross-region RTT (140ms) artificially paced write concurrency. Prompted relocation of staging into `us-central-1`.
