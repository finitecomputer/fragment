---
type: source
title: Nordic Field Application Engineer Call — Beacon v2.1 UART Drop Errata
captured: 2026-09-22
participants: [Priya Nair, Henrik Lindholm (Nordic FAE)]
---
# Raw Call Notes: Beacon v2.1 UART Framing Drops

- Customer symptoms: Beacon v2.1 boards dropped 1 in ~400 telemetry bursts below -10°C.
- Root cause confirmed by Henrik: internal HFRCO clock drifted +3.8% at sub-zero temperatures when running UART at **460800 baud** without external crystal handoff (`HFCLK` wasn't started before `UARTE0` TX enable).
- Exact fix shipped in `fw-2.11.0`: dropped sensor-to-radio UART from **460800 baud to 115200 baud** AND forced explicit `TASKS_HFCLKSTART` wait (minimum 420 microseconds) before waking `UARTE0`.
- Note: `Beacon v2` (STM32L4) was unaffected because it runs SPI instead of UART for the LoRa transceiver.
