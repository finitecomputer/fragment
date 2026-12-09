---
title: "Relay-C Starlink Mini PMTUD Blackhole"
severity: P2
incident_lead: Tariq Hassan
date: 2026-10-08
---
# Incident: Relay-C Starlink Mini PMTUD Blackhole (P2)

- **Incident Lead:** Tariq Hassan
- **Date:** 2026-10-08

## Summary & Root Cause
Relay-C pilot units at Cascade Hydro stalled on TLS handshakes over Starlink Mini because WireGuard tunnel MTU was 1420 instead of 1360. Clamped TCP MSS to 1320.
