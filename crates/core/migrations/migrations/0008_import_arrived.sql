-- Whether a move's files reached its Yes's agent (`Move::arrived`): a
-- retry's new stage keeps it, so a box's roster naming someone else leaves
-- the move with the person who said Yes. A row before this step arrived if
-- its state (or the state it was held from) is one an import began.
ALTER TABLE moves ADD COLUMN arrived INTEGER NOT NULL DEFAULT 0;
UPDATE moves SET arrived = 1 WHERE state IN ('importing', 'retiring', 'moved') OR (state = 'held' AND held_from IN ('importing', 'retiring', 'moved'));
