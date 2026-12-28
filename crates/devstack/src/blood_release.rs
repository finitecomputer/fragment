//! The Blood compiler the stranger client (clients/desktop-blood) is built
//! with, pinned: its version and the SHA-256 of each platform's release
//! tarball. Nothing else lives in this file, so a cache of the unpacked
//! compiler (`target/tools`) can key on it alone. Moving the pin:
//! docs/pinned-blood.md.

/// Blood 0.0.25 (2026-12-27). Blood is pre-alpha and releases almost every
/// day; the client's `workspace.blood` pins the same version, and its
/// `package.lock` pins Blood's own packages at this release's tag.
pub const BLOOD_VERSION: &str = "0.0.25";

/// One platform's tarball: `blood-<BLOOD_VERSION>-<platform>.tar.gz` at
/// https://github.com/anomalyco/blood/releases/download/v<BLOOD_VERSION>/.
#[derive(Debug, PartialEq, Eq)]
pub struct Tarball {
    /// Blood's name for the platform (`linux-x86_64`), as in the file name.
    pub platform: &'static str,
    /// Its line in that release's SHA256SUMS.txt.
    pub sha256: &'static str,
}

/// From https://github.com/anomalyco/blood/releases/download/v0.0.25/SHA256SUMS.txt,
/// fetched over https on 2026-12-28 (the release carries no signature), and
/// the linux-x86_64 tarball checked against its line the same day.
pub const TARBALLS: [Tarball; 3] = [
    Tarball { platform: "linux-arm64", sha256: "68a0dd09f4386ee8a39c4120857e015fc94afa1830ca98341bb7a0fb294b2249" },
    Tarball { platform: "linux-x86_64", sha256: "0c5e90877eda2a174500dbe02f37b35b0c5e771a7e60919b3eb42cb517fd7e84" },
    Tarball { platform: "macos-arm64", sha256: "d480f13c805a11a829297fd5dcc9cb0cef71fbcbbacae87725dd3edaabdbe566" },
];
