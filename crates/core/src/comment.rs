//! Comments on a fragment's pages (docs/api.md, Comments; FIN-205): a
//! member points at an element of an app's page and leaves a note there,
//! for the people in it and for an agent told to act on it. The platform
//! keeps them, one store for every app (cell/src/comments.rs), so no app
//! has to build its own (the doc template's notes, the old annotation
//! kit, each did).
//!
//! Here: what a comment may be, checked once for every way one is added
//! (`check`), and what each use of them asks `permit::decide` for (`READ`,
//! `WRITE`, `RESOLVE`, `delete`). Who may is `decide`'s alone, and whose a
//! comment is, `permit::owner_is`.

use std::fmt;

use crate::permit::Action;
use fragment_proto::{limits, AddComment, CommentTarget, ErrorCode, FragmentKind, Role};

/// Reading an app's comments: a member's read, signed in. No share link or
/// public floor reaches it: a link counts as a viewer only where it is
/// brought, and the comments' routes never bring it.
pub const READ: Action = Action::Read(Role::Viewer);
/// Adding a comment or a reply: a member's act of their own. An agent's
/// owner reads through it (`READ`) but never comments through it.
pub const WRITE: Action = Action::Act(Role::Viewer);
/// Resolving or reopening a thread: its editors' and its owner's.
pub const RESOLVE: Action = Action::Act(Role::Editor);

/// Deleting a comment: its author's own act (`own`, `permit::owner_is`), or
/// an editor's on anyone's.
pub fn delete(own: bool) -> Action {
    if own {
        WRITE
    } else {
        RESOLVE
    }
}

/// An element's size, and its page's width, at most this many CSS pixels:
/// anything larger is not a page.
pub const PIXELS_MAX: u32 = 100_000;
/// A tag's name, at most this many characters (`custom-element-names`).
pub const TAG_MAX_CHARS: usize = 64;
/// Where in its element a comment was clicked, in thousandths: its far
/// edge.
pub const AT_MAX: u16 = 1000;

/// Why a comment is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Its words are empty, once trimmed.
    Empty,
    /// Its words are longer than `COMMENT_TEXT_MAX_CHARS`: their length.
    TooLong(usize),
    /// A first comment names no element, or a reply names one.
    Target,
    /// Its target is not one the picker sends: which part, and why.
    BadTarget(&'static str),
    /// Comments are on apps' pages: not a chat's, an agent's or another
    /// kind's.
    Kind,
}

impl Refusal {
    pub fn code(&self) -> ErrorCode {
        ErrorCode::InvalidRequest
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Empty => write!(f, "a comment says something: its text is empty"),
            Refusal::TooLong(n) => write!(f, "a comment is at most {} characters, not {n}", limits::COMMENT_TEXT_MAX_CHARS),
            Refusal::Target => write!(f, "a comment points at an element (`target`) or replies to a thread (`replyTo`), one of the two"),
            Refusal::BadTarget(why) => write!(f, "a comment's target: {why}"),
            Refusal::Kind => write!(f, "comments are on apps' pages, not on chats or agents"),
        }
    }
}

/// A comment checked: its words, trimmed, and its target or thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub text: String,
    pub target: Option<CommentTarget>,
    pub reply_to: Option<i64>,
}

/// Whether a fragment of `kind` takes comments: an app's pages (a site is
/// an app), not a chat, an agent, a person's skills or sessions.
pub fn takes_comments(kind: FragmentKind) -> bool {
    matches!(kind, FragmentKind::App | FragmentKind::Brain)
}

/// A comment as one may be added: words, at most the bound, and either an
/// element (a first comment) or a thread (a reply).
pub fn check(add: AddComment) -> Result<Checked, Refusal> {
    let text = add.text.trim().to_string();
    if text.is_empty() {
        return Err(Refusal::Empty);
    }
    let chars = text.chars().count();
    if chars > limits::COMMENT_TEXT_MAX_CHARS {
        return Err(Refusal::TooLong(chars));
    }
    match (&add.target, add.reply_to) {
        (Some(t), None) => check_target(t)?,
        (None, Some(id)) if id > 0 => {}
        _ => return Err(Refusal::Target),
    }
    Ok(Checked { text, target: add.target, reply_to: add.reply_to })
}

fn check_target(t: &CommentTarget) -> Result<(), Refusal> {
    let within = |s: &str, max: usize| s.chars().count() <= max;
    if !t.path.starts_with('/') || !within(&t.path, limits::COMMENT_PATH_MAX_CHARS) {
        return Err(Refusal::BadTarget("its path starts with / and is at most COMMENT_PATH_MAX_CHARS"));
    }
    if t.selector.trim().is_empty() || !within(&t.selector, limits::COMMENT_SELECTOR_MAX_CHARS) {
        return Err(Refusal::BadTarget("its selector names the element, at most COMMENT_SELECTOR_MAX_CHARS"));
    }
    // none: an agent named it by selector alone
    let tag_ok = t.tag.len() <= TAG_MAX_CHARS && t.tag.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !tag_ok {
        return Err(Refusal::BadTarget("its tag is an element's name, lower case, or none"));
    }
    if !within(&t.text, limits::COMMENT_ELEMENT_TEXT_MAX_CHARS) || !within(&t.html, limits::COMMENT_ELEMENT_HTML_MAX_CHARS) {
        return Err(Refusal::BadTarget("its text and html are cut to COMMENT_ELEMENT_TEXT_MAX_CHARS and COMMENT_ELEMENT_HTML_MAX_CHARS"));
    }
    if t.width > PIXELS_MAX || t.height > PIXELS_MAX || t.viewport > PIXELS_MAX {
        return Err(Refusal::BadTarget("its size and the page's width are pixels on a screen"));
    }
    if t.at_x.is_some_and(|x| x > AT_MAX) || t.at_y.is_some_and(|y| y > AT_MAX) {
        return Err(Refusal::BadTarget("where it was clicked is thousandths of the element, 0 to 1000"));
    }
    // an area: its size within its element, both or neither, ending inside
    // it (summed wider than u16: a size near its top would wrap)
    let inside = |at: Option<u16>, size: u16| u32::from(at.unwrap_or(0)) + u32::from(size) <= u32::from(AT_MAX);
    match (t.at_w, t.at_h) {
        (None, None) => {}
        (Some(w), Some(h)) if w > 0 && h > 0 && inside(t.at_x, w) && inside(t.at_y, h) => {}
        _ => return Err(Refusal::BadTarget("an area is its width and height in thousandths of its element, inside it")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> CommentTarget {
        CommentTarget {
            path: "/".into(),
            selector: "main > button:nth-of-type(2)".into(),
            tag: "button".into(),
            text: "Save".into(),
            html: "<button class=\"save\">Save</button>".into(),
            width: 120,
            height: 40,
            viewport: 1280,
            at_x: Some(250),
            at_y: Some(500),
            at_w: None,
            at_h: None,
        }
    }

    fn add(text: &str, target: Option<CommentTarget>, reply_to: Option<i64>) -> AddComment {
        AddComment { text: text.into(), target, reply_to }
    }

    /// Goal: a first comment names its element; a reply names its thread.
    /// Method: one of each, their words trimmed.
    #[test]
    fn a_comment_is_on_an_element_or_a_thread() {
        let first = check(add("  Say \"Save changes\"  ", Some(target()), None)).unwrap();
        assert_eq!((first.text.as_str(), first.target.is_some(), first.reply_to), ("Say \"Save changes\"", true, None));
        let reply = check(add("Done", None, Some(7))).unwrap();
        assert_eq!((reply.target, reply.reply_to), (None, Some(7)));
    }

    /// Goal: a comment is one of the two, never both or neither, and a
    /// thread is a real id.
    #[test]
    fn both_or_neither_is_refused() {
        assert_eq!(check(add("x", Some(target()), Some(3))), Err(Refusal::Target));
        assert_eq!(check(add("x", None, None)), Err(Refusal::Target));
        assert_eq!(check(add("x", None, Some(0))), Err(Refusal::Target));
        assert_eq!(check(add("x", None, Some(-2))), Err(Refusal::Target));
    }

    /// Goal: words are said and bounded. Method: empty, spaces, the bound,
    /// one past it (by characters, not bytes).
    #[test]
    fn words_are_bounded() {
        assert_eq!(check(add("", None, Some(1))), Err(Refusal::Empty));
        assert_eq!(check(add(" \n\t", None, Some(1))), Err(Refusal::Empty));
        let at = "é".repeat(limits::COMMENT_TEXT_MAX_CHARS);
        assert!(check(add(&at, None, Some(1))).is_ok());
        let past = "é".repeat(limits::COMMENT_TEXT_MAX_CHARS + 1);
        assert_eq!(check(add(&past, None, Some(1))), Err(Refusal::TooLong(limits::COMMENT_TEXT_MAX_CHARS + 1)));
    }

    /// Goal: a target is one the picker could send. Method: each part
    /// wrong in turn.
    #[test]
    fn a_target_is_checked() {
        let bad = |f: fn(&mut CommentTarget)| {
            let mut t = target();
            f(&mut t);
            matches!(check(add("x", Some(t), None)), Err(Refusal::BadTarget(_)))
        };
        assert!(bad(|t| t.path = "index.html".into()));
        assert!(bad(|t| t.path = format!("/{}", "a".repeat(limits::COMMENT_PATH_MAX_CHARS))));
        assert!(bad(|t| t.selector = " ".into()));
        assert!(bad(|t| t.selector = "a".repeat(limits::COMMENT_SELECTOR_MAX_CHARS + 1)));
        assert!(bad(|t| t.tag = "BUTTON".into()));
        assert!(bad(|t| t.tag = "a b".into()));
        assert!(bad(|t| t.tag = "a".repeat(TAG_MAX_CHARS + 1)));
        assert!(bad(|t| t.text = "a".repeat(limits::COMMENT_ELEMENT_TEXT_MAX_CHARS + 1)));
        assert!(bad(|t| t.html = "a".repeat(limits::COMMENT_ELEMENT_HTML_MAX_CHARS + 1)));
        assert!(bad(|t| t.viewport = PIXELS_MAX + 1));
        assert!(bad(|t| t.width = PIXELS_MAX + 1));
        assert!(bad(|t| t.at_x = Some(AT_MAX + 1)));
        assert!(bad(|t| t.at_y = Some(AT_MAX + 1)));
        // an area: both sizes, inside its element
        let mut area = target();
        (area.at_w, area.at_h) = (Some(500), Some(300));
        assert!(check(add("x", Some(area), None)).is_ok());
        assert!(bad(|t| (t.at_w, t.at_h) = (Some(500), None)));
        assert!(bad(|t| (t.at_w, t.at_h) = (Some(0), Some(10))));
        assert!(bad(|t| (t.at_w, t.at_h) = (Some(800), Some(10))));
        // sizes past every element's, whose sum with the point passes u16's
        assert!(bad(|t| (t.at_x, t.at_w, t.at_h) = (Some(1), Some(u16::MAX), Some(10))));
        assert!(bad(|t| (t.at_y, t.at_w, t.at_h) = (Some(1), Some(10), Some(u16::MAX))));
        // a target from before the click's point was kept has none
        let mut old = target();
        (old.at_x, old.at_y) = (None, None);
        assert!(check(add("x", Some(old), None)).is_ok());
        // an agent's: a page and a selector, nothing it saw
        let named = CommentTarget { path: "/".into(), selector: "#plants li:nth-of-type(2)".into(), tag: String::new(), text: String::new(), html: String::new(), width: 0, height: 0, viewport: 0, at_x: None, at_y: None, at_w: None, at_h: None };
        assert!(check(add("x", Some(named), None)).is_ok());
        // a custom element's name is a tag
        let mut custom = target();
        custom.tag = "todo-item".into();
        assert!(check(add("x", Some(custom), None)).is_ok());
    }

    /// Goal: what each use of comments asks `permit::decide` for lets a
    /// member read and comment, editors and the owner resolve, an author
    /// delete their own and an editor anyone's; and nothing for a share
    /// link's holder, a public app's stranger, the signed-out, or an
    /// agent's owner commenting through it.
    #[test]
    fn who_reads_comments_resolves_and_deletes() {
        use crate::permit::{decide, Facts, Standing, Verdict};
        use fragment_proto::Visibility;
        let may = |visibility, standing, action| matches!(decide(&Facts { visibility, standing, action }), Verdict::Allow(_));
        let member = |role| Standing { member: Some(role), signed: true, ..Standing::default() };
        for visibility in [Visibility::Members, Visibility::Link, Visibility::Public] {
            let viewer = member(Role::Viewer);
            assert!(may(visibility, viewer, READ) && may(visibility, viewer, WRITE) && may(visibility, viewer, delete(true)));
            assert!(!may(visibility, viewer, RESOLVE) && !may(visibility, viewer, delete(false)), "{visibility:?}");
            for role in [Role::Editor, Role::Owner] {
                assert!(may(visibility, member(role), RESOLVE) && may(visibility, member(role), delete(false)), "{role:?}");
            }
            // a stranger, signed in; the signed-out
            let stranger = Standing { signed: true, ..Standing::default() };
            for s in [stranger, Standing::default()] {
                assert!(!may(visibility, s, READ) && !may(visibility, s, WRITE), "{visibility:?} {s:?}");
            }
            // an agent's owner reads what it reads, and comments nothing through it
            let through = Standing { owns_member_agent: true, signed: true, ..Standing::default() };
            assert!(may(visibility, through, READ) && !may(visibility, through, WRITE));
        }
        // the comments' routes never bring the link: a link-holder is a stranger
        let held = Standing { link: true, signed: true, ..Standing::default() };
        assert!(may(Visibility::Link, held, READ), "what a link would lend, were it brought");
        // an agent for its owner: capped at editor, so it resolves at most as one
        let agent = Standing { member: Some(Role::Owner), signed: true, cap: Some(crate::permit::Cap { agent: None, owner: Some(Role::Owner) }), ..Standing::default() };
        assert!(may(Visibility::Members, agent, RESOLVE) && may(Visibility::Members, agent, delete(false)));
    }

    /// Goal: apps' pages take comments, and brains' (a site of pages);
    /// chats, agents, skills and sessions do not.
    #[test]
    fn which_kinds_take_comments() {
        assert!(takes_comments(FragmentKind::App) && takes_comments(FragmentKind::Brain));
        for k in [FragmentKind::Chat, FragmentKind::Agent, FragmentKind::Skills, FragmentKind::Sessions] {
            assert!(!takes_comments(k), "{k:?}");
        }
    }
}
