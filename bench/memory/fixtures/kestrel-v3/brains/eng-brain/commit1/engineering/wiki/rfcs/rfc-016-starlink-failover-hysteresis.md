---
title: "RFC-016: Relay-C Failover Hysteresis"
status: Accepted
author: Tariq Hassan
date: 2026-10-21
---
# RFC-016: Relay-C Failover Hysteresis

- **Status:** Accepted
- **Author:** Tariq Hassan
- **Date:** 2026-10-21

## Proposal
Requires 3 consecutive failed LTE-M heartbeats (90s) before failing over to Starlink Mini, and **10 minutes** of clean LTE-M before failing back to cellular (approved by Engineering).
