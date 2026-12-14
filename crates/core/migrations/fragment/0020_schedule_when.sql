-- Fragment, step 20: optional generic pre-fire query guard (`ScheduleWhen`) on
-- `record_schedules`. `when_spec` holds canonical JSON of `ScheduleWhen`, and
-- `when_life` binds cross-fragment guards to the target fragment's `npub` at
-- schedule-creation time (so a recreated fragment under the same name is never
-- queried silently). Existing rows have NULL and fire unconditionally.
ALTER TABLE record_schedules ADD COLUMN when_spec TEXT;
ALTER TABLE record_schedules ADD COLUMN when_life TEXT;
