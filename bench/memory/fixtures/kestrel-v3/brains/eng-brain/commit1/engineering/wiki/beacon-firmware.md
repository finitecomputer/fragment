---
title: Beacon Firmware
summary: Firmware lines for Beacon v2 and Beacon v2.1.
updated: 2026-10-15
---
# Beacon Firmware

## Current Releases
- **Beacon v2 (STM32L4):** `fw-2.8.4` (stable). Battery life ~34 months at 60s reporting interval.
- **Beacon v2.1 (nRF5340):** `fw-2.11.2` (stable). Adds dual-axis accelerometer and hardware AES-GCM framing.

## Known Issues Summary
- Early `Beacon v2.1` units shipped with `fw-2.10.0` had intermittent serial drops on cold boot; fixed in `fw-2.11.0`. See [[engineering/raw/2026-09-22-nordic-uart-errata.md|raw vendor errata]] for exact register/baud timings.
- OTA delta updates cap at 48 KiB per chunk to survive weak rural LTE-M links.
