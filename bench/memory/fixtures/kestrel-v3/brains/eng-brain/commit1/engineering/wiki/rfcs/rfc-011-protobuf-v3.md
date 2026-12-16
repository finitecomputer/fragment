---
title: "RFC-011: Telemetry Wire Schema v3"
status: Accepted
author: Devon Park
date: 2026-08-12
---
# RFC-011: Telemetry Wire Schema v3

- **Status:** Accepted
- **Author:** Devon Park
- **Date:** 2026-08-12

## Proposal
Switches field payload framing from CBOR to compact Protobuf-lite, cutting LTE-M cellular bytes by 27% per Beacon.
