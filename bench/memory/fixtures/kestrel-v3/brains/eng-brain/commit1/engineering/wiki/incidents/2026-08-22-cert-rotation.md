---
title: "mTLS Client Cert Expiry on Relay-B Batch #4"
severity: P1
incident_lead: Sofia Alvarez
date: 2026-08-22
---
# Incident: mTLS Client Cert Expiry on Relay-B Batch #4 (P1)

- **Incident Lead:** Sofia Alvarez
- **Date:** 2026-08-22

## Summary & Root Cause
62 Relay-B units from manufacturing lot B4 shipped with 1-year bootstrap certs instead of 5-year certs. Emergency OTA cert rotation completed with 18 minutes of telemetry gap (buffered locally, zero data loss).
