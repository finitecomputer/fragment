-- Fragment, step 20: an agent fragment's host, where its agent runs: one
-- of its owner's computers or the platform (fragment_core::host). Its
-- `computer` meta becomes its `host` (a computer's id reads as it did),
-- and an ended agent's row names the host it is still to leave. The
-- release before reads `computer`: this step makes the release that
-- reads `host` forward only (docs/MODEL.md, Schemas), as an object that
-- took it refuses the older code.
UPDATE meta SET key = 'host' WHERE key = 'computer';
ALTER TABLE ended_agents RENAME COLUMN computer TO host;
