---
title: "RFC-018: Webhook HMAC-SHA256 Timestamped Signatures"
status: Accepted
author: Mei-Ling Chen
date: 2026-10-04
---
# RFC-018: Webhook HMAC-SHA256 Timestamped Signatures

- **Status:** Accepted
- **Author:** Mei-Ling Chen
- **Date:** 2026-10-04

## Proposal
Adds `X-Kestrel-Timestamp` replay protection (5-minute skew tolerance) on all customer alert webhooks.
