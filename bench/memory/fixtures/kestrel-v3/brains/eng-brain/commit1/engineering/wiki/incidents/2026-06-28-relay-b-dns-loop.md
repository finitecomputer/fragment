---
title: "Relay-B Cellular DNS Watchdog Loop"
severity: P1
incident_lead: Tariq Hassan
date: 2026-06-28
---
# Incident: Relay-B Cellular DNS Watchdog Loop (P1)

- **Incident Lead:** Tariq Hassan
- **Date:** 2026-06-28

## Summary & Root Cause
Carrier DNS outage caused 190 Relay-B units to reboot every 90 seconds instead of falling back to secondary SIM. Patched modem manager to fail over to SIM-2 after 2 failed probes.
