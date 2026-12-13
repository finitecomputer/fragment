-- The owner's open chat checks for a pending reply on list updates.
-- Never scan the agent's full email history to find none.
CREATE INDEX agent_mail_drafts ON agent_mail(seq) WHERE state = 'draft';
