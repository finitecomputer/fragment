---
title: "Alert Webhook Thundering Herd"
severity: P2
incident_lead: Mei-Ling Chen
date: 2026-07-15
---
# Incident: Alert Webhook Thundering Herd (P2)

- **Incident Lead:** Mei-Ling Chen
- **Date:** 2026-07-15

## Summary & Root Cause
Northstar Utilities' endpoint returned HTTP 429 for 40 minutes, backing up the shared webhook queue for 3 other tenants. Isolated webhook workers into per-tenant NATS consumers.
