-- Fragment, step 28: an operation may declare what it answers (`output`
-- in fragment.json, MCP's `outputSchema`; FIN-1306), installed beside its
-- input schema and checked against every answer. Code installed before
-- it declares none, as every operation did.
ALTER TABLE code_ops ADD COLUMN output TEXT;
