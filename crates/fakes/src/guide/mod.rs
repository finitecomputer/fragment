//! Guide-capture stand-ins (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS):
//! fictional data for tutorial captures; replace with FIN-1137 scenario
//! deploys.
//!
//! Everything in this module exists so a laptop's `cargo xtask dev` can show
//! real Finite screens for Google (Calendar, Gmail, Drive, contacts) and
//! Linear without real accounts. It is reachable only when `xtask dev` is
//! started with `FRAGMENT_DEV_GUIDE_PROVIDERS=1` (xtask/src/dev_guide.rs is
//! the one place that starts any of it); the e2e and every deployed
//! environment never mount it. Telegram's and Slack's guide workspaces
//! (`Telegram::start_guide`, `Slack::start_guide`) are the same kind of
//! stand-in and sit beside those fakes. All data is fictional (`example.com`
//! addresses, made-up names). The debt ledger's "Guide-capture stand-ins"
//! entry says when to delete all of it.

pub mod days;
pub mod google_calendar;
pub mod google_workspace;
pub mod linear;
