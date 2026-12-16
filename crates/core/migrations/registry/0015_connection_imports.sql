-- An import of a connection's grant sent to Pipes (FIN-588): written in
-- the turn it is sent, before it goes, and deleted once Pipes answers it
-- with a known outcome. One whose outcome is unknown, or that a restart of
-- the Registry cut off, may still land at Pipes, so it is kept until it no
-- longer may (`until`), and a wipe waits it out
-- (fragment_core::connection_signin::IMPORTS_HELD). A WorkOS user and a
-- time, nothing else: past ones go at the next import, and a wipe's
-- `registry` step deletes the person's.
CREATE TABLE connection_imports (
  id INTEGER PRIMARY KEY, issuer TEXT NOT NULL, subject TEXT NOT NULL, until INTEGER NOT NULL);
