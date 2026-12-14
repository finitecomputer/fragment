//! Operator-published broadcast announcements (`/api/admin/notifications`),
//! stored once in the Registry and merged into `GET /api/notices` per person
//! (filtered by audience and join time, with per-person read/dismiss acks kept
//! in each person's `PrincipalCell`).

use fragment_proto::notice::{Announcement, AnnouncementCreate, AnnouncementList};
use serde::{Deserialize, Serialize};

use super::calls::Call;

/// `POST /announcements/new`: an operator creates a broadcast announcement.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementNew {
    pub by: String,
    pub announcement: AnnouncementCreate,
}

impl Call for AnnouncementNew {
    const PATH: &'static str = "/announcements/new";
    type Answer = Announcement;
}

/// `POST /announcements/list`: newest announcements (active and retracted).
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementListCall {}

impl Call for AnnouncementListCall {
    const PATH: &'static str = "/announcements/list";
    type Answer = AnnouncementList;
}

/// `POST /announcements/retract`: retract an announcement so no one sees it.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementRetract {
    pub by: String,
    pub id: String,
}

impl Call for AnnouncementRetract {
    const PATH: &'static str = "/announcements/retract";
    type Answer = Announcement;
}
