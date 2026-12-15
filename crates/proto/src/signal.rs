//! A person's read-only linked device. The directory and pairing offer are
//! session-only. Its private archive owns all Brain choices.
use serde::{Deserialize, Serialize};

/// A device action that takes no arguments.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SignalAction {}

/// Change sharing for one directory entry. Confirm only after the owner agrees to erase history.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignalChatChange {
    pub chat_id: String,
    pub opted_in: bool,
    #[serde(default)]
    pub send_to_brain: bool,
    #[serde(default)]
    pub confirm: bool,
}

/// The current device and its discovery results. No keys or archived content.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SignalState {
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub offer: Option<SignalOffer>,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub account_hint: Option<String>,
    pub chats: Vec<SignalChat>,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub fragment: Option<String>,
    /// Disconnect succeeded, but the archive could not be wiped.
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// True when unsharing would erase messages. Repeat with confirm.
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub confirm: bool,
}

/// The current pairing offer or linked account hint.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SignalOffer {
    pub state: SignalPhase,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub qr: Option<SignalQr>,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub message: Option<String>,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub account_hint: Option<String>,
}

/// The phase of the linked device.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SignalPhase {
    Qr,
    Linking,
    Linked,
    Revoked,
    Expired,
    Error,
}

/// A square QR matrix in row-major order. Each dark module is a 1.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SignalQr {
    pub size: u32,
    pub dark: String,
}

/// One discovered conversation. The archive holds its Brain setting.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SignalChat {
    pub chat_id: String,
    pub kind: SignalChatKind,
    pub name: String,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub member_count: Option<u32>,
    pub opted_in: bool,
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub epoch: Option<u64>,
}

/// A direct message or group.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SignalChatKind {
    Dm,
    Group,
}
