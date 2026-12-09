---
type: source
title: Relay-C Firmware Release Notes (v2.14.0 - v2.14.3)
captured: 2026-09-22
author: Devon Park
---
# Relay-C Firmware Release Notes (Sept 2026)

## v2.14.3 (2026-09-22)
- **Fixed:** Resolved the intermittent watchdog reboot condition (`ERR-WD-402`) triggered when dual-modem units toggled cellular registration while logging high-rate telemetry bursts.
- **Rollout:** Promoted to `stable` channel across affected dual-modem Relay-C customer fleets.

## v2.14.1 (2026-09-11)
- **Fixed:** Resolved a cold-start LTE attach watchdog reset fault (`ERR-WD-318`) observed on single-modem units after extended sub-zero power cycles.
- **Rollout:** Promoted to `stable` channel for cold-weather deployments.

## v2.14.0 (2026-09-05)
- Added structured backoff metrics for Starlink Mini standby transitions.
