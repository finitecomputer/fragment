---
title: "EU868 Duty-Cycle Saturation"
severity: P2
incident_lead: Priya Nair
date: 2026-04-11
---
# Incident: EU868 Duty-Cycle Saturation (P2)

- **Incident Lead:** Priya Nair
- **Date:** 2026-04-11

## Summary & Root Cause
14 Beacon v2 units in Bavaria exceeded the 1% EU868 sub-band duty cycle after an aggressive retry loop during storm attenuation. Fixed by exponential jitter backoff (15s to 300s) in fw-2.8.1.
