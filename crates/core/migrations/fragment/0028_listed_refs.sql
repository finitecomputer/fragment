-- Fragment, step 28: listed records kept by what each is about (docs/api.md,
-- "Listed records"; cell/src/listed.rs): each member's newest record of a
-- listed kind a channel and `ref`, a record with no `ref` being about its
-- channel (`fragment_core::listed::about`), so a wait about one thing
-- stands beside its poster's others. `asks` is whom it asks, so a row
-- carries what waits on its member first. Each of step 2's `listed` rows
-- comes with its record's own `ref`, read from the record (one longer than
-- a listed value, which the platform keys by its digest, and one whose
-- record the channel no longer keeps, are about their channel), and step
-- 2's table goes: this release is forward only (docs/MODEL.md), as the one
-- before would read and write a table that is no longer the copy.
CREATE TABLE IF NOT EXISTS listed_refs (
  channel TEXT NOT NULL, principal TEXT NOT NULL, about TEXT NOT NULL, seq INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL,
  fields TEXT NOT NULL, asks TEXT, last INTEGER NOT NULL, PRIMARY KEY (channel, principal, about));
INSERT OR IGNORE INTO listed_refs (channel, principal, about, seq, at, kind, fields, asks, last)
  SELECT l.channel, l.principal,
    COALESCE(CASE WHEN json_type(r.body, '$.ref') = 'text' AND length(json_extract(r.body, '$.ref')) BETWEEN 1 AND 128 THEN json_extract(r.body, '$.ref') END, l.channel),
    l.seq, l.at, l.kind, l.fields,
    COALESCE(CASE WHEN json_type(r.body, '$.asks') = 'text' THEN substr(json_extract(r.body, '$.asks'), 1, 128) END, json_extract(l.fields, '$.asks')), l.last
  FROM listed l LEFT JOIN records r ON r.channel = l.channel AND r.seq = l.seq AND json_valid(r.body);
DROP TABLE listed;
