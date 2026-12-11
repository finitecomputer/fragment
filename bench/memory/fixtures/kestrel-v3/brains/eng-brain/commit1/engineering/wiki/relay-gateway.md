---
title: Relay Gateways (Relay-B vs Relay-C)
summary: Hardware specs and rollout status for Relay-B and Relay-C.
updated: 2026-10-18
---
# Relay Gateways

## Relay-B (Current Production Fleet)
- Deployed across 1,420 customer sites.
- Dual-SIM LTE-M modem (AT&T + T-Mobile fallback), 8 GB eMMC ring buffer (holds 14 days of local telemetry during backhaul outage).
- Known limitation: watchdog timer resets modem after 90 seconds of DNS timeout.

## Relay-C (Next-Gen Pilot — Owned by Tariq Hassan)
- Adds PoE+ and native Starlink Mini Ethernet failover alongside LTE-M.
- 32 GB industrial NVMe ring buffer (holds 60 days offline).
- Pilot deployments active at Cascade Hydro (6 units) and Redrock Mining (4 units).
- Remaining blocker before GA: thermal throttling above 58°C inside unvented NEMA-4X cabinets (fix scheduled for rev-C3 heatsink).
