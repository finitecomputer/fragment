---
title: Deployments & Environments
summary: Deployment targets, promotion gates, and rollback instructions.
updated: 2026-10-28
---
# Deployments & Environments

## Staging
- Primary staging target: **`us-central-1` on host `box-delta`** (`staging-us.kestrel.internal`).
- Canary soak window: 60 minutes with synthetic load replay before production promotion.
- Deploy command: `kestrel-deploy promote --env staging --host box-delta`.

## Production
- Production runs across `us-central-1` (`prod-core-1`) and `eu-central-1` (`prod-eu-1`).
- Rollbacks require tagging the previous green SHA with `rollback-<YYYYMMDD>` and running `kestrel-deploy rollback --fast`.
- Release captain approves every production deploy during business hours (Mon–Thu, 14:00–21:00 UTC). Friday production deploys are frozen except for P0 hotfixes.
