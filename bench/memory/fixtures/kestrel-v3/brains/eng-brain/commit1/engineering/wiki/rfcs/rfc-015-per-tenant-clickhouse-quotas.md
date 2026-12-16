---
title: "RFC-015: Per-Tenant ClickHouse Query Quotas"
status: Accepted
author: Mei-Ling Chen
date: 2026-09-18
---
# RFC-015: Per-Tenant ClickHouse Query Quotas

- **Status:** Accepted
- **Author:** Mei-Ling Chen
- **Date:** 2026-09-18

## Proposal
Prevents large dashboard exports from starving real-time alert queries by capping ad-hoc tenant queries at 8 GB RAM and 15s wall time.
