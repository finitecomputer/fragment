//! The package manager that installs node_modules, pinned: pnpm, its
//! version and the npm registry's integrity of each platform's standalone
//! binary. Nothing else lives in this file, so CI's cache of the unpacked
//! tools (`target/tools`) keys on it and node_release.rs alone. Moving the
//! pin: docs/pinned-node.md.

/// pnpm 12.22.0 (2026-11-17), the newest 12.x at least 14 days old when
/// pinned: 12 is the line pnpm releases as `latest` since 2026-08-26, and
/// its binary runs with no Node of its own.
pub const PNPM_VERSION: &str = "12.22.0";

/// One platform's binary: the npm package `@pnpm/exe.<platform>`, whose
/// tarball holds it alone, at `package/pnpm`.
#[derive(Debug, PartialEq, Eq)]
pub struct Tarball {
    /// pnpm's name for the platform (`darwin-arm64`), as in the package name.
    pub platform: &'static str,
    /// The registry's `dist.integrity` for it: `sha512-<base64>`.
    pub integrity: &'static str,
}

/// From https://registry.npmjs.org/@pnpm%2Fexe.<platform>/12.22.0, each
/// `dist.integrity` checked against the tarball it names and its
/// `dist.signatures` entry verified against the registry's key
/// SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U
/// (https://registry.npmjs.org/-/npm/v1/keys), 2026-12-01.
pub const TARBALLS: [Tarball; 4] = [
    Tarball { platform: "darwin-arm64", integrity: "sha512-CU0m1tFFVW2QD2PDVTsdejYGoPzhMq04l/MnwhpCuM2iBXkMXqV52kH24U5A2SYULV4Y/TTYsKL5InKZblVNvw==" },
    Tarball { platform: "darwin-x64", integrity: "sha512-XjVoliuAZjcyQJVymR+n3xmkw3SBME3Sg7wjKBTNbOaTGe3RLIkXt8D9YXOoSnET8gyhQrY8fwThFT+Ki6IVNw==" },
    Tarball { platform: "linux-arm64", integrity: "sha512-1MZ3GfFCFckquAJP6WZ985Lrd5MP5YNA7vPZH79W+1QVzwl55fVMdsAOczdGnFeU4jqMwERnk129/1g9zYxhDw==" },
    Tarball { platform: "linux-x64", integrity: "sha512-iBAZAYCYoow6g0aObKmprKkIBGO72mK4KFfqIrY7jIdHRkAbN67tcN0zgaPE39UAEdMcrkLhLwEml+VMxf8h8Q==" },
];
