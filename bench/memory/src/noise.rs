//! Deterministic large-org distractor generator (`--scale 0|1|2|3 --noise-seed <u64>`).
//!
//! Generates realistic 4–12 KiB operational standups, regional customer QBRs,
//! field maintenance reports, and near-duplicate entity chatter inside each Brain's
//! `<wiki>/archive/` subtree so the total seeded world scales cleanly from ~40 KiB
//! (scale 0, smoke) to ~0.7 MB (scale 1), ~1.8 MB (scale 2), or ~3.5 MB (scale 3)
//! without bloating git or contradicting any hand-written gold signal facts.

use std::collections::BTreeMap;

/// Simple deterministic SplitMix64 PRNG so noise generation is 100% reproducible
/// across platforms and Rust versions.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % slice.len();
        &slice[idx]
    }

    fn range(&mut self, lo: u64, hi_excl: u64) -> u64 {
        lo + (self.next_u64() % (hi_excl - lo).max(1))
    }
}

/// Generates deterministic distractor files keyed by logical Brain name.
/// - `scale = 0`: no distractors (fast smoke / unit test world)
/// - `scale = 1`: ~90 large archival pages (~650 KiB)
/// - `scale = 2`: ~220 large archival pages (~1.6 MiB)
/// - `scale = 3`: ~420 large archival pages (~3.2 MiB)
pub fn generate_noise(scale: u8, seed: u64) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    if scale == 0 {
        return out;
    }

    let mut rng = Rng(seed ^ ((scale as u64).wrapping_mul(0x517c_c1b7_2722_0a95)));
    let (eng_n, sales_n, ops_n) = match scale {
        1 => (32, 32, 26),
        2 => (80, 80, 60),
        _ => (150, 150, 120),
    };

    let eng = out.entry("eng-brain".to_string()).or_default();
    for i in 0..eng_n {
        let path = format!("engineering/archive/field-telemetry-log-{:03}.md", i + 1);
        eng.insert(path, build_eng_doc(&mut rng, i + 1));
    }

    let sales = out.entry("sales-brain".to_string()).or_default();
    for i in 0..sales_n {
        let path = format!("sales/archive/regional-account-digest-{:03}.md", i + 1);
        sales.insert(path, build_sales_doc(&mut rng, i + 1));
    }

    let ops = out.entry("ops-brain".to_string()).or_default();
    for i in 0..ops_n {
        let path = format!("ops/archive/warehouse-batch-audit-{:03}.md", i + 1);
        ops.insert(path, build_ops_doc(&mut rng, i + 1));
    }

    out
}

const REGIONS: &[&str] = &[
    "Pacific Northwest Corridor",
    "Upper Midwest Distribution",
    "Great Basin Mining Loop",
    "Northern Plains Wind Belt",
    "Central Valley Microgrid",
    "Gulf Industrial Corridor",
    "Appalachian Substation Ring",
    "Intermountain Hydro Basin",
];

// Deliberately near-match distractor names that never collide with gold entities!
const DISTRACTOR_CUSTOMERS: &[&str] = &[
    "Northcrest Electric Co-op",
    "Northridge Grid Partners",
    "Redstone Quarry Holdings",
    "Redpine Forestry Power",
    "Cascading Waters Municipal",
    "Summit Ridge Aggregates",
    "Harborlight Container Terminal",
    "Prairie Crest Energy",
    "Ironpeak Cold Storage",
    "Baltic Coast Logistics",
    "Vanguard Water Treatment",
    "Alpine Crest Ski Lifts",
];

const DISTRACTOR_OWNERS: &[&str] = &[
    "Nolan Grant",
    "Tessa Morales",
    "Caleb Cho",
    "Mina Takahashi",
    "Owen Brooks",
    "Kendra Shaw",
    "Gavin Price",
    "Aisha Bello",
];

const DISTRACTOR_PROJECTS: &[&str] = &[
    "Project Horizon (Dashboard UI refresh)",
    "Project Halcyon (Antenna bracket redesign)",
    "Project Meridian (Billing export CSV)",
    "Project Solstice (Battery thermal sticker)",
    "Project Vantage (Installer mobile checklist)",
    "Project Cobalt (PCB silkscreen cleanup)",
];

fn build_eng_doc(rng: &mut Rng, idx: usize) -> String {
    let region = rng.pick(REGIONS);
    let author = rng.pick(DISTRACTOR_OWNERS);
    let proj = rng.pick(DISTRACTOR_PROJECTS);
    let month = rng.range(1, 10);
    let day = rng.range(1, 28);
    let mut s = format!(
        "---\ntitle: \"Field Telemetry & Reliability Digest #{idx:03} — {region}\"\ndate: 2026-{month:02}-{day:02}\nauthor: {author}\n---\n# Field Telemetry Digest #{idx:03} — {region}\n\n\
        Routine archival capture for {region}, compiled by {author} in support of {proj}.\n\n"
    );
    for section in 1..=8 {
        let cust = rng.pick(DISTRACTOR_CUSTOMERS);
        let nodes = rng.range(18, 220);
        let rssi = rng.range(82, 118);
        let drop_bp = rng.range(1, 24);
        let lat_ms = rng.range(410, 1890);
        let volts = rng.range(345, 368);
        let temp_c = rng.range(4, 41);
        s.push_str(&format!(
            "## Site Segment {section}: {cust}\n\
            - Monitored {nodes} field sensors across feeder cluster {idx}-{section} with median LoRa RSSI -{rssi} dBm and frame loss 0.{drop_bp:02}%.\n\
            - Gateway packet forwarding p95 held at {lat_ms} ms over primary LTE-M carrier; backup SIM standby check passed with zero manual intervention.\n\
            - Median cell voltage measured {}.{:#02} V at enclosure ambient {temp_c}°C; no abnormal vibration spectra or capacitor ESR drift detected.\n\
            - Routine ClickHouse rollup queries for {cust} completed within tenant memory bounds; archival Parquet chunks verified against SHA-256 manifests.\n\
            - Follow-up note by {author}: scheduled quarterly bracket torque inspection and routine antenna VSWR sweep with field crew next month.\n\n",
            volts / 100,
            volts % 100
        ));
    }
    s
}

fn build_sales_doc(rng: &mut Rng, idx: usize) -> String {
    let cust = rng.pick(DISTRACTOR_CUSTOMERS);
    let rep = rng.pick(DISTRACTOR_OWNERS);
    let region = rng.pick(REGIONS);
    let month = rng.range(1, 10);
    let day = rng.range(1, 28);
    let mut s = format!(
        "---\ntitle: \"Account Activity & Pipeline Digest #{idx:03} — {cust}\"\ndate: 2026-{month:02}-{day:02}\nowner: {rep}\n---\n# Regional Account Digest #{idx:03} — {cust}\n\n\
        Archival commercial notes for {cust} ({region}), logged by {rep}.\n\n"
    );
    for touch in 1..=8 {
        let other = rng.pick(DISTRACTOR_CUSTOMERS);
        let sensors = rng.range(30, 310);
        let arr_k = rng.range(24, 140);
        let disc = rng.range(3, 9);
        s.push_str(&format!(
            "## Touchpoint {touch}: Quarterly Check-in & Scoping\n\
            - Reviewed fleet expansion sizing (~{sensors} standard sensors, est. ${arr_k}k ARR) under standard list terms with {disc}% annual-prepay consideration.\n\
            - Customer operations team asked how {other} stages spare brackets across remote substations; shared generic onboarding checklist and standard SLA brochure.\n\
            - Procurement confirmed standard Net-30 invoicing and routine certificate-of-insurance renewal; no custom engineering exceptions or non-standard SLAs requested.\n\
            - Action logged by {rep}: send updated training slide deck and confirm attendance for next regional user roundtable in {region}.\n\n"
        ));
    }
    s
}

fn build_ops_doc(rng: &mut Rng, idx: usize) -> String {
    let region = rng.pick(REGIONS);
    let lead = rng.pick(DISTRACTOR_OWNERS);
    let month = rng.range(1, 10);
    let day = rng.range(1, 28);
    let mut s = format!(
        "---\ntitle: \"Fulfillment & Supply Audit #{idx:03} — {region}\"\ndate: 2026-{month:02}-{day:02}\nowner: {lead}\n---\n# Fulfillment & Supply Audit #{idx:03}\n\n\
        Routine archival supply-chain lot record compiled by {lead} covering regional kits shipped to {region}.\n\n"
    );
    for lot in 1..=8 {
        let cust = rng.pick(DISTRACTOR_CUSTOMERS);
        let boxes = rng.range(6, 48);
        let cable_glands = rng.range(40, 320);
        let din_rails = rng.range(12, 95);
        s.push_str(&format!(
            "## Lot Check {lot}: Kit Batch K-{idx:03}-{lot}\n\
            - Packed {boxes} weatherized mounting kits ({cable_glands} cable glands, {din_rails} DIN-rail clips, desiccant packs, and tamper seals) destined for {cust}.\n\
            - Barcode manifest matched packing slip 100%; electrostatic bag integrity and torque-wrench calibration stickers verified prior to pallet wrap.\n\
            - Standard freight carrier pickup logged cleanly within normal warehouse schedule; zero transit damage claims reported on delivery receipt.\n\
            - Archival sign-off by {lead}: retain lot traceability sheet for standard warranty audit window.\n\n"
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_deterministic_and_scales() {
        let a = generate_noise(1, 42);
        let b = generate_noise(1, 42);
        assert_eq!(a, b);
        let bytes1: usize = a.values().flat_map(|m| m.values()).map(String::len).sum();
        assert!(bytes1 > 400_000, "scale 1 should exceed 400 KiB, got {bytes1}");
        let c = generate_noise(0, 42);
        assert!(c.is_empty());
    }
}
