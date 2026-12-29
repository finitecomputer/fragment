//! `fragment waiting`: what waits on you in every fragment, and its answer
//! (docs/api.md, "Waiting on you"; `fragment_proto::waiting`). The list is
//! the signer's own (`GET /api/fragments`): a person's, or, on an agent's
//! computer, its owner's as the agent may read it (the signer names `for`
//! itself), or `--for` whom an agent's key names. Each wait's record is read
//! for what it offers; answering is the asked identity's own post, which the
//! platform takes only from them (`permit::may_answer`), so an agent never
//! answers for its owner.

use anyhow::Result;
use fragment_proto::waiting::{self, Waiting};
use fragment_proto::{ChannelPage, FragmentList, IdentityView, Posted, PostRecord};
use serde::Serialize;

use crate::api::{encode_q, AgentMode, Client, Code, CodedError, Signer};

/// One wait on someone, as `fragment waiting` prints it.
#[derive(Debug, Serialize)]
pub struct Shown {
    pub fragment: String,
    pub channel: String,
    pub seq: i64,
    /// Who waits: the record's poster.
    pub from: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    pub at: i64,
    /// Where to look, in the fragment's site.
    pub open: String,
    /// What it may be answered with: its actions' ops, then `dismissed`;
    /// none once its channel no longer keeps its record.
    pub answers: Vec<String>,
}

fn coded(code: Code, msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(CodedError { code, msg: msg.into() })
}

fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// Whom the list is read for, and the `for` its reads name: `--for`
/// someone (an agent's key, for its owner), the one an agent's computer
/// acts for already (its signer names `for` itself), or the signer.
fn whom(c: &Client, of: Option<&str>) -> Result<(String, Option<String>)> {
    match (&c.signer, of) {
        (Signer::Agent(AgentMode { acting_for: Some(who), .. }), None) => Ok((who.clone(), None)),
        (Signer::Agent(AgentMode { acting_for: Some(who), .. }), Some(other)) if other != who => {
            Err(coded(Code::InvalidUsage, format!("this computer's agent acts for {who}: it reads no one else's list")))
        }
        (Signer::Agent(AgentMode { acting_for: Some(who), .. }), Some(_)) => Ok((who.clone(), None)),
        (_, Some(other)) => Ok((other.to_string(), Some(other.to_string()))),
        (_, None) => {
            let me: IdentityView = c.call_as(c.get("/api/identities/me")?)?;
            Ok((me.id, None))
        }
    }
}

/// `?for=` whom a read names, after a query's other parts (`&`) or alone.
fn for_q(of: Option<&str>, sep: char) -> String {
    of.map(|o| format!("{sep}for={}", encode_q(o))).unwrap_or_default()
}

/// Where a wait's record is read, for whom the list was (`of`).
fn record_path(fragment: &str, channel: &str, seq: i64, of: Option<&str>) -> String {
    format!("/api/f/{fragment}/channels/{channel}?after={}&limit=1{}", seq - 1, for_q(of, '&'))
}

/// A wait's record, read as the list was (`of`): what it offers, or none
/// (its channel no longer keeps it, or it no longer reads as a wait).
fn record(c: &Client, fragment: &str, channel: &str, seq: i64, of: Option<&str>) -> Result<Option<Waiting>> {
    let page: ChannelPage = c.call_as(c.get(&record_path(fragment, channel, seq, of))?)?;
    Ok(page.records.into_iter().find(|r| r.seq == seq).and_then(|r| serde_json::from_str(r.body.get()).ok()).and_then(|body| Waiting::read(&body)))
}

/// What waits on `of` (else the signer), the newest first, each with what
/// its record offers.
pub fn list(c: &Client, of: Option<&str>) -> Result<Vec<Shown>> {
    let (who, of) = whom(c, of)?;
    let v: FragmentList = c.call_as(c.get(&format!("/api/fragments{}", for_q(of.as_deref(), '?')))?)?;
    let now = now_ms();
    let mut out = vec![];
    for f in &v.fragments {
        for r in &f.listed {
            let Some(w) = waiting::listed(r).filter(|w| w.waits_on(&who, now)) else { continue };
            let Some(seq) = w.seq else { continue };
            let offered = record(c, &f.name, w.channel, seq, of.as_deref())?;
            // none when its record is gone: no record says whom it asks
            let answers: Vec<String> = offered.as_ref().map(|o| o.actions.iter().map(|a| a.op.clone()).chain([waiting::DISMISSED.into()]).collect()).unwrap_or_default();
            out.push(Shown {
                fragment: f.name.clone(),
                channel: w.channel.to_string(),
                seq,
                from: w.from.to_string(),
                title: w.title.to_string(),
                text: w.text.map(str::to_string),
                until: w.until,
                at: w.at,
                open: offered.and_then(|o| o.open).unwrap_or_else(|| "/".into()),
                answers,
            });
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.at));
    Ok(out)
}

/// Answers the wait at (`fragment`, `channel`, `seq`) with `answer`: one of
/// its actions' ops, or `dismissed`; its `ref` carried back. Its id is the
/// wait's (`waiting::answer_id`), as the shell's is, so the same answer from
/// both is one post.
pub fn answer(c: &Client, fragment: &str, channel: &str, seq: i64, answer: &str) -> Result<Posted> {
    if seq < 1 || !fragment_proto::valid_channel_name(channel) {
        return Err(coded(Code::InvalidUsage, "name the wait by its fragment, channel and seq (`fragment waiting`)"));
    }
    let w = record(c, fragment, channel, seq, None)?.ok_or_else(|| coded(Code::NotFound, format!("no wait at {fragment} {channel}/{seq}: `fragment waiting` lists what is waiting for you")))?;
    if answer != waiting::DISMISSED && !w.actions.iter().any(|a| a.op == answer) {
        let offered: Vec<&str> = w.actions.iter().map(|a| a.op.as_str()).chain([waiting::DISMISSED]).collect();
        return Err(coded(Code::InvalidUsage, format!("this wait is answered with one of: {}", offered.join(", "))));
    }
    let body = serde_json::to_value(waiting::answer(answer, channel, seq, w.reference.as_deref()))?;
    let post = PostRecord { id: waiting::answer_id(channel, seq), body };
    c.call_as(c.post_json_by_id(&format!("/api/f/{fragment}/channels/{channel}"), &post)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: an agent's key listing for its owner (`--for`) reads each
    /// wait's record for them too, as it read the list: as itself alone,
    /// a fragment its owner is in and it is not refuses it.
    #[test]
    fn a_record_is_read_for_whom_the_list_was() {
        assert_eq!(record_path("trip", "asks", 7, None), "/api/f/trip/channels/asks?after=6&limit=1");
        assert_eq!(record_path("trip", "asks", 7, Some("npub1owner")), "/api/f/trip/channels/asks?after=6&limit=1&for=npub1owner");
        assert_eq!(for_q(Some("npub1owner"), '?'), "?for=npub1owner");
        assert_eq!(for_q(None, '?'), "");
    }
}
