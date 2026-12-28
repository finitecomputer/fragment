-- Whether a move's files reached its Yes's agent (`Move::arrived`): a
-- retry's new stage keeps it, so a box's roster naming someone else leaves
-- the move with the person who said Yes. A row before this step arrived if
-- an import began under its Yes: its state (or the state it was held from)
-- is one an import began, or it has an agent and an import so far
-- (`generation`, never reset), as one tried again from a new stage has. A
-- Yes after staff's restart reads so too: kept, for staff to offer again.
ALTER TABLE moves ADD COLUMN arrived INTEGER NOT NULL DEFAULT 0;
UPDATE moves SET arrived = 1
WHERE state IN ('importing', 'retiring', 'moved')
  OR (state = 'held' AND held_from IN ('importing', 'retiring', 'moved'))
  OR (agent IS NOT NULL AND generation > 0);
