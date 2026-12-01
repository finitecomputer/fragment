//! A computer's egress intercepts (cell/intercepts.mjs): their budget.
//!
//! A container takes at most `INTERCEPTS_MAX` intercept entries, and one
//! past them throws ("You can't configure more than 128 egress
//! interceptors"), so a start that asks for more fails, or a save can't
//! reach the backups. A host caught on one scheme costs `SCHEME_COST` of
//! them (spike S3, measured on Cloudflare: commit c4226594b). A start
//! registers the platform's own hosts, every catalog host and each host
//! its agents' Vault secrets go to, all at once, so the three shares are
//! bounded together: the platform's (fixed, here), a deployment's
//! catalog's (`catalog_fits`, which a deployment's config check runs:
//! xtask `catalog_of`) and a person's Vault's (`VAULT_HOSTS_MAX`).

/// The most intercept entries one container takes (Cloudflare Containers).
pub const INTERCEPTS_MAX: usize = 128;
/// What one host costs on one scheme: an entry over IPv4 and one over IPv6.
pub const SCHEME_COST: usize = 2;
/// The schemes a swap host (a catalog's or a Vault's) is caught on:
/// HTTPS alone (intercepts.mjs `swapped`), as a provider's SDK calls it.
/// Caught on HTTP too, a host cost twice as much, and the connection
/// catalog outgrew the room (docs/computers.md, "Environment").
pub const SWAP_SCHEMES: usize = 1;
/// What one swap host costs.
pub const HOST_COST: usize = SWAP_SCHEMES * SCHEME_COST;
/// The platform's own hosts a start registers, each on HTTP alone
/// (intercepts.mjs `intercept`): `api`, `model`, `codestorage` (a local
/// fleet's) and `fpac` (a start on a disk) `.fragment.internal`.
pub const START_HOSTS: usize = 4;
/// The backups' gateway, on HTTP alone, which each save, restore and disk
/// export registers for itself (the Sandbox SDK's `DirectoryBackup`;
/// cell/entry.mjs `#intercept`).
pub const BACKUPS_HOSTS: usize = 1;
/// The platform's share.
pub const PLATFORM_COST: usize = (START_HOSTS + BACKUPS_HOSTS) * SCHEME_COST;
/// The hosts kept for a person's Vault, a catalog's counted like any
/// other: a computer registers each Vault host as its own, so what a
/// catalog changes never takes a Vault's room. A Vault refusing a host past
/// them is FIN-812's: until then a Vault may name more, and its computer
/// may not start.
pub const VAULT_HOSTS_MAX: usize = 8;
/// The hosts a running container may gain past its start: an intercept is
/// never taken back while it runs, so a Vault host moved (`armSwap`) or a
/// catalog host a deploy adds (a takeover's `arm`) is registered beside the
/// old one until it stops. Kept free at a start, so a few such changes in
/// one life still fit; past them the new host goes uncaught until the next
/// start (FIN-612).
pub const RUNNING_GAIN_HOSTS: usize = 8;
/// The most hosts a deployment's catalog may catch: what is left once the
/// platform's share, a full Vault's and a running container's gain are
/// counted.
pub const CATALOG_HOSTS_MAX: usize = (INTERCEPTS_MAX - PLATFORM_COST - (VAULT_HOSTS_MAX + RUNNING_GAIN_HOSTS) * HOST_COST) / HOST_COST;

// the shares fit one container, or this crate doesn't build
const _: () = assert!(PLATFORM_COST + (CATALOG_HOSTS_MAX + VAULT_HOSTS_MAX + RUNNING_GAIN_HOSTS) * HOST_COST <= INTERCEPTS_MAX);

/// Whether a catalog catching `hosts` hosts (`Catalog::intercepts`, as a
/// computer registers them) leaves every computer's egress room for the
/// platform's own and a full Vault's.
pub fn catalog_fits(hosts: usize) -> Result<(), String> {
    if hosts <= CATALOG_HOSTS_MAX {
        return Ok(());
    }
    Err(format!(
        "they catch {hosts} hosts, and a computer's egress has room for at most {CATALOG_HOSTS_MAX}: {INTERCEPTS_MAX} entries, {HOST_COST} a host, beside the platform's {PLATFORM_COST}, a Vault's {VAULT_HOSTS_MAX} hosts and {RUNNING_GAIN_HOSTS} a running container may gain (fragment_core::computer::egress). Past it, computers would fail to start"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catalog_fits_up_to_what_the_platform_a_full_vault_and_a_running_gain_leave() {
        assert_eq!(CATALOG_HOSTS_MAX, 43);
        assert_eq!(catalog_fits(CATALOG_HOSTS_MAX), Ok(()));
        let refused = catalog_fits(CATALOG_HOSTS_MAX + 1).unwrap_err();
        assert!(refused.contains("they catch 44 hosts") && refused.contains("room for at most 43"), "{refused}");
        // the most a start and a save then ask for, and what the container
        // may gain while it runs, are within the 128
        assert!(PLATFORM_COST + (CATALOG_HOSTS_MAX + VAULT_HOSTS_MAX + RUNNING_GAIN_HOSTS) * HOST_COST <= INTERCEPTS_MAX);
    }
}
