-- Fragment, step 23: a meter batch names the ledger it is sent to (FIN-222:
-- an app moves between a person and an org). A move cuts its outbox: the
-- rows made before it, and any batch waiting, go to the owner they were
-- made under, never the next one. A batch without one goes to the owner
-- now, as every batch did before.
ALTER TABLE meter_batches ADD COLUMN payer TEXT;
