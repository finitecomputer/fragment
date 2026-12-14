---
title: System Architecture
summary: High-level overview of Kestrel's field telemetry stack.
updated: 2026-09-10
---
# System Architecture

Kestrel Field Systems operates three connected tiers:
1. **Beacon Sensors** (`Beacon v2`, `Beacon v2.1`): battery-powered solar-assisted field nodes measuring vibration, temperature, and line load.
2. **Relay Gateways** (`Relay-B`, `Relay-C`): DIN-rail edge concentrators bridging up to 64 Beacons over sub-GHz LoRaWAN to cellular LTE-M / Starlink backhaul.
3. **Cloud Ingest**: Rust ingestion workers writing telemetry frames into ClickHouse (`telemetry_raw`, 180-day hot retention) and Parquet archives in object storage (7-year cold retention).

Owned by Staff Engineer **Devon Park** (ingest) and Firmware Lead **Priya Nair** (edge).
