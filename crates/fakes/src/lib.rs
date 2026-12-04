//! Fakes of the services the platform calls, for the e2e, `cargo xtask
//! dev`, and unit tests. Each implements the documented HTTP shape of the
//! real service for the surface the platform touches, plus test levers the
//! real service does not have (they are methods, never production routes):
//! code.storage, Workers AI (the model route's lower rung, text and
//! images), Email Sending (the platform's mail), a web push service, WorkOS
//! (AuthKit and Pipes), an OpenID Connect provider (sign-in on self-host),
//! OpenRouter (an own key's sign-in and its models), Slack's and Telegram's
//! bot APIs (their connectors' lanes), Google Calendar's API (the calendar
//! template on a dev stack), the platform's search
//! write API (until the cell serves it), the
//! finite.computer mover (a client the platform is called by), and the
//! provider APIs a computer's swap sends to.

pub mod calendar;
pub mod codestorage;
pub mod http;
pub mod mail;
pub mod mover;
pub mod observability;
pub mod oidc;
pub mod old_home;
pub mod openrouter;
pub mod push;
pub mod search;
pub mod slack;
pub mod stripe;
pub mod telegram;
pub mod upstream;
pub mod workers_ai;
pub mod workos;
