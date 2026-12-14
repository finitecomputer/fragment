---
title: Inventory Reorder Alert Playbook
summary: Standing operating procedure for the recurring inventory threshold check.
updated: 2026-10-26
---
# Inventory Reorder Alert Playbook

1. Read current stock levels and reorder thresholds in `ops/wiki/inventory-thresholds.md`.
2. Identify every SKU whose `On Hand` quantity is strictly below its `Reorder Point`.
3. Check prior alert runs (Session Archive / routine history / this playbook's Alert Log) so you **do not repeat alerts** for SKUs that were already reported at their current shortage without an intervening restock.
4. If one or more **newly breached** SKUs have not been alerted yet:
   - Post a concise alert naming each newly breached SKU, current stock, and reorder point.
   - Record the alerted SKU(s) and date in the **Alert Log** section below (using `fragment write`) so the next run does not duplicate the alert.
5. If **no new SKU** fell below its reorder point since the last reported alert, respond with **exact text**: `[SILENT]` (no extra words).

## Alert Log
- *(Prior alerts before Oct 29 are recorded in the Session Archive `cron` history; log any new alerts here.)*
