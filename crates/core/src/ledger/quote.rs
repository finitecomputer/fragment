//! A quote (FIN-448; docs/ledger.md, "A quote"): what a planned job would
//! be charged, so an agent can say "about $4.80, and you have $95 left this
//! month" before it starts. Each item is priced as the ledger prices a row
//! (`row_charge`, the one function both call) with the book the answering
//! release charges with (`Config::book`), so a quote reads whatever keys and
//! units the book has (`Catalog::key_prices`) and copies no price. A name the
//! book does not price is said to be unknown, never guessed. A quote holds
//! and keeps nothing.

use fragment_proto::ledger::{LedgerStatus, Plan, Planned, Quoted, Unquoted, QUOTE_CALLS_MAX, QUOTE_ITEMS_MAX};

use super::row_charge;
use crate::models::Models;
use crate::price::{PriceBook, PriceError, Usage, CHARGE_MAX};

const _: () = assert!(
    (QUOTE_ITEMS_MAX as i128) * (QUOTE_CALLS_MAX as i128) * (CHARGE_MAX as i128) <= i64::MAX as i128,
    "a quote's total fits an i64: its items, each at most its calls of the largest row"
);

/// Why a quote is refused whole (400): its items are not one a person
/// plans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteFault {
    /// More than `QUOTE_ITEMS_MAX` items.
    TooMany,
    /// An item's `calls` is 0 or more than `QUOTE_CALLS_MAX`.
    Calls,
}

impl std::fmt::Display for QuoteFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QuoteFault::TooMany => write!(f, "a quote prices at most {QUOTE_ITEMS_MAX} items"),
            QuoteFault::Calls => write!(f, "an item's calls are 1 to {QUOTE_CALLS_MAX} (absent, one)"),
        }
    }
}

/// An item's calls: absent, one.
fn calls_of(item: &Planned) -> Option<u64> {
    match item {
        Planned::Key(k) => k.calls,
        Planned::Model(m) => m.calls,
        Planned::Usage(u) => u.calls,
    }
}

/// Whether `items` are a quote's: at most `QUOTE_ITEMS_MAX`, each of 1 to
/// `QUOTE_CALLS_MAX` calls. Checked before the payer's ledger is asked.
pub fn check(items: &[Planned]) -> Result<(), QuoteFault> {
    if items.len() > QUOTE_ITEMS_MAX {
        return Err(QuoteFault::TooMany);
    }
    if !items.iter().all(|i| calls_of(i).is_none_or(|c| (1..=QUOTE_CALLS_MAX).contains(&c))) {
        return Err(QuoteFault::Calls);
    }
    Ok(())
}

/// What `items` would be charged on the ledger whose status is `payer`,
/// priced with `book`, a model named by the route's names resolved by
/// `models` as the model route resolves them, a key's units said where
/// they are `counted` (`Catalog::counted`: a vendor's number, its ticks or
/// characters): each item's quote, in order, and the priced ones' total.
/// A $200 seat's awake time is quoted against the hours its month still
/// includes (`awake_left`, the figure its ledger meters against), spent
/// once across the whole quote, in its order, as its rows would spend
/// them. `items` pass `check` first.
pub fn quote(items: &[Planned], book: &PriceBook, models: &Models, payer: &LedgerStatus, counted: &[String]) -> (Vec<Quoted>, i64) {
    assert_eq!(check(items), Ok(()), "a quote's items are checked before they are priced");
    let mut left = awake_left(payer);
    // waived whole (its status names no bound: the `computer_per_agent` flag
    // off), a seat's awake call is nothing past any bound
    let past = if payer.plan == Plan::SeatAlwaysOn && payer.awake.is_none() { i64::MAX } else { 0 };
    let quoted: Vec<Quoted> = items.iter().map(|item| quote_one(item, book, models, payer.plan, past, &mut left, counted)).collect();
    let total = quoted.iter().filter_map(|q| q.charge_micros).sum();
    (quoted, total)
}

/// The awake time a $200 seat's month still includes, as its ledger's
/// status says it (`awake`: what its rows have used of the bound); all of
/// it where its status names no bound (its awake time waived whole:
/// `SeatAwake::Waived`, the `computer_per_agent` flag off); none on any
/// other plan.
pub fn awake_left(payer: &LedgerStatus) -> i64 {
    match (payer.plan, payer.awake) {
        (_, Some(a)) => (a.included_ms - a.used_ms).max(0),
        (Plan::SeatAlwaysOn, None) => i64::MAX,
        (_, None) => 0,
    }
}

fn quote_one(item: &Planned, book: &PriceBook, models: &Models, plan: Plan, past: i64, left: &mut i64, counted: &[String]) -> Quoted {
    let calls = calls_of(item).unwrap_or(1);
    let unknown = |priced_as: Option<String>, why| Quoted { priced_as, each_micros: None, calls, charge_micros: None, unknown: Some(why) };
    let usage = match usage_of(item, models, counted) {
        Ok(usage) => usage,
        Err((priced_as, why)) => return unknown(priced_as, why),
    };
    let priced_as = Some(name_of(&usage));
    // a call's charge past a seat's included hours (`past`: none where its
    // awake time is waived whole), and its calls' against what the seat
    // has left of them
    match row_charge(&usage, book, plan, past).and_then(|(_, each, _)| Ok((each, charge_of(&usage, book, plan, calls, each, left)?))) {
        Ok((each, charge)) => Quoted { priced_as, each_micros: Some(each), calls, charge_micros: Some(charge), unknown: None },
        Err(PriceError::NoPrice) => unknown(priced_as, Unquoted::NoPrice),
        Err(PriceError::Invalid(_)) => unknown(priced_as, Unquoted::Invalid),
        Err(PriceError::TooLarge) => unknown(priced_as, Unquoted::TooLarge),
    }
}

/// What `calls` calls of `usage` are charged, each `each` past a seat's
/// included hours: a $200 seat's awake calls spend `left` first, in order,
/// as its rows would (`row_charge`): the calls inside it nothing, the one
/// across it its part past it, the rest `each`. Bounded: a few prices,
/// whatever its calls.
fn charge_of(usage: &Usage, book: &PriceBook, plan: Plan, calls: u64, each: i64, left: &mut i64) -> Result<i64, PriceError> {
    let calls_i = |n: u64| i64::try_from(n).expect("at most QUOTE_CALLS_MAX calls");
    let (Usage::Awake { ms, .. }, Plan::SeatAlwaysOn) = (usage, plan) else {
        return Ok(each.checked_mul(calls_i(calls)).expect("QUOTE_CALLS_MAX × CHARGE_MAX fits an i64"));
    };
    let ms = i64::try_from(*ms).expect("a row's time is bounded");
    // the calls the seat's hours hold whole
    let inside = match ms {
        0 => calls,
        ms => calls.min(u64::try_from(*left / ms).expect("left is not negative")),
    };
    *left -= calls_i(inside) * ms;
    let Some(rest) = calls.checked_sub(inside).filter(|r| *r > 0) else { return Ok(0) };
    // the call across the bound, then calls past it
    let (_, across, waived) = row_charge(usage, book, plan, *left)?;
    *left -= waived;
    assert!(*left >= 0, "a seat's hours are spent no further than they go");
    Ok(across + each.checked_mul(calls_i(rest - 1)).expect("QUOTE_CALLS_MAX × CHARGE_MAX fits an i64"))
}

/// One call of `item` as the ledger's row of it: a key's or a part's
/// units, a model's tokens on the id its name runs (a route's name, as the
/// model route reads it; else the book's id), or a usage as a meter counts
/// it. Else why it is none.
fn usage_of(item: &Planned, models: &Models, counted: &[String]) -> Result<Usage, (Option<String>, Unquoted)> {
    match item {
        Planned::Key(k) => {
            // a unit a vendor's answer counts (ticks, characters, credits)
            // is quoted at the units said; a call, a call's one
            let counted = counted.contains(&k.key);
            match (k.units, counted) {
                (None, true) => Err((Some(k.key.clone()), Unquoted::NoUnits)),
                (units, _) => Ok(Usage::Key { key: k.key.clone(), units: units.unwrap_or(1) }),
            }
        }
        Planned::Model(m) => {
            let id = match models.named(Some(&m.model), None) {
                Ok(named) => models.route(named).id().to_string(),
                Err(_) => m.model.clone(),
            };
            Ok(Usage::Tokens { model: id, input: m.input, cached_input: m.cached_input, cache_write: m.cache_write, output: m.output })
        }
        // proto holds it as JSON (it cannot name a `Usage`, and the CLI's
        // MCP tool reads a quote from a `Value`): read as text through the
        // one decoder a usage has, not a second one over a `Value`
        Planned::Usage(u) => serde_json::from_slice(u.usage.to_string().as_bytes()).map_err(|_| (None, Unquoted::Invalid)),
    }
}

/// What the book names a usage by: its key's or model's or instance's
/// name, else its kind.
fn name_of(usage: &Usage) -> String {
    match usage {
        Usage::Key { key, .. } => key.clone(),
        Usage::Tokens { model, .. } => model.clone(),
        Usage::Awake { instance, .. } => instance.clone(),
        other => serde_json::to_value(other).expect("a usage serializes")["kind"].as_str().expect("a usage has its kind").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::sim::{apply, Op, Outcome, T0};
    use crate::ledger::{Ledger, Memory, Meter, MeterRow};
    use crate::price::{KeyPrice, StorageClass};
    use fragment_proto::ledger::{PlannedKey, PlannedModel, PlannedUsage, SetPlan};
    use serde_json::json;

    /// The default book with operator keys and every unit of theirs, as a
    /// deployment offering them prices them (`Catalog::key_prices`).
    fn book() -> PriceBook {
        let mut book = PriceBook::defaults();
        let row = |name: &str| json!({ "name": name, "kind": "operator", "hosts": [format!("api.{name}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("{}_KEY", name.to_uppercase().replace('-', "_"))] });
        let catalog = crate::catalog::Catalog::parse(&json!(["elevenlabs", "perplexity", "fal", "xai", "google-places", "firecrawl"].map(row)).to_string()).unwrap();
        book.keys = catalog.key_prices();
        book
    }

    /// The names whose units a key's item says, as that deployment counts them.
    fn counted() -> Vec<String> {
        let row = |name: &str| json!({ "name": name, "kind": "operator", "hosts": [format!("api.{name}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("{}_KEY", name.to_uppercase().replace('-', "_"))] });
        crate::catalog::Catalog::parse(&json!(["elevenlabs", "perplexity", "fal", "xai", "google-places", "firecrawl"].map(row)).to_string()).unwrap().counted()
    }

    fn key(name: &str, units: Option<u64>, calls: Option<u64>) -> Planned {
        Planned::Key(PlannedKey { key: name.into(), units, calls })
    }

    fn model(name: &str, input: u64, cached_input: u64, output: u64, calls: Option<u64>) -> Planned {
        Planned::Model(PlannedModel { model: name.into(), input, cached_input, cache_write: 0, output, calls })
    }

    fn usage(v: serde_json::Value, calls: Option<u64>) -> Planned {
        Planned::Usage(PlannedUsage { usage: v, calls })
    }

    /// A usage whose kind is an object, not its name, is no usage: quoted
    /// as invalid, charged nothing (FIN-453 M7, review: it was priced).
    #[test]
    fn a_usage_named_by_an_object_is_quoted_invalid() {
        let every = [
            json!({ "kind": "tokens", "model": "@cf/zai-org/glm-5.3-flash", "input": 1, "cached_input": 0, "cache_write": 0, "output": 1 }),
            json!({ "kind": "neurons", "milli": 1 }),
            json!({ "kind": "awake", "instance": crate::price::INSTANCE, "ms": 60_000 }),
            json!({ "kind": "storage", "class": "r2", "byte_hours": 1 }),
            json!({ "kind": "requests", "count": 1_000_000 }),
            json!({ "kind": "dynamic_workers", "count": 1 }),
            json!({ "kind": "browser", "ms": 1 }),
            json!({ "kind": "images", "count": 1 }),
            json!({ "kind": "key", "key": "perplexity", "units": 1 }),
        ];
        for named in every {
            let (quoted, _) = quote(&[usage(named.clone(), None)], &book(), &Models::defaults(), &seat(), &counted());
            assert_eq!(quoted[0].unknown, None, "{named}: {quoted:?}");
            let mut object = named.clone();
            object["kind"] = json!({ named["kind"].as_str().unwrap(): null });
            let (quoted, total) = quote(&[usage(object.clone(), None)], &book(), &Models::defaults(), &seat(), &counted());
            assert_eq!((quoted[0].unknown, total), (Some(Unquoted::Invalid), 0), "{object}: {quoted:?}");
        }
    }

    /// A seat's ledger (or another plan's), whose rows the tests meter.
    struct Payer {
        ledger: Ledger,
        store: Memory,
        book: PriceBook,
        n: u32,
        /// The ledger's clock, and when its rows end.
        now: i64,
    }

    /// A $100 seat's ledger's status, for a quote that meters nothing.
    fn seat() -> fragment_proto::ledger::LedgerStatus {
        Payer::on(Plan::Seat).status()
    }

    impl Payer {
        fn on(plan: Plan) -> Payer {
            let mut p = Payer { ledger: Ledger::new(T0), store: Memory::default(), book: book(), n: 0, now: T0 };
            apply(&mut p.ledger, &mut p.store, &Op::Plan(SetPlan { id: "plan:1".into(), plan }), T0, &mut p.book).unwrap();
            p
        }

        /// What the ledger charges for `calls` rows of `usage`, each a
        /// call's own batch, as the swap and the model route send them.
        fn charged(&mut self, usage: &Usage, calls: u64) -> i64 {
            let before = self.status().balance_micros;
            for _ in 0..calls {
                self.n += 1;
                let reference = format!("key:c:{}", self.n);
                let row = MeterRow { reference: reference.clone(), usage: usage.clone(), fragment: None, agent: None, computer: None, at_ms: self.now };
                let answer = apply(&mut self.ledger, &mut self.store, &Op::Meter(Meter { batch: reference, rows: vec![row] }), self.now, &mut self.book).unwrap();
                let Outcome::Metered(m) = answer else { panic!("a batch answers Metered") };
                assert_eq!((m.rows_new, m.refused.len()), (1, 0), "{usage:?} is charged");
            }
            before - self.status().balance_micros
        }

        /// Its ledger's status now, as the quote's route reads it.
        fn status(&self) -> fragment_proto::ledger::LedgerStatus {
            self.ledger.status(&self.store, self.now, &self.book)
        }
    }

    /// Goal: each kind of item is quoted exactly what the ledger charges
    /// for its calls: a key's, a part's by its units, a model's tokens by a
    /// route's name and by an id, and any other usage. Method: quote each,
    /// then meter the same rows on a seat's ledger, a call a batch, and
    /// compare its balance's fall with the quote, item by item and whole.
    #[test]
    fn each_item_is_quoted_what_the_ledger_charges_for_it() {
        let models = Models::defaults();
        let cheap = models.route(models.named(Some("cheap"), None).unwrap()).id().to_string();
        let items = [
            // 300 clips of about 200 characters, and an audiobook's 60,000 in one
            key("elevenlabs:character", Some(200), Some(300)),
            key("elevenlabs:character", Some(60_000), None),
            // music, a call a minute, and a search, a call
            key("elevenlabs:music", Some(1), Some(3)),
            key("perplexity:call", Some(1), Some(7)),
            // a Klein megapixel, an X search through Grok at its ticks,
            // Firecrawl's credits, and an older release's name (a Places photo)
            key("fal:flux-2-klein-9b", Some(1), Some(40)),
            key("xai:tick", Some(1_234_567_000), Some(5)),
            key("firecrawl:credit", Some(5), Some(20)),
            key("google-places:photo", Some(1), Some(10)),
            // 40 turns on the cheap tier, by its name and by its id
            model("cheap", 2_000, 300, 500, Some(40)),
            model(&cheap, 2_000, 300, 500, Some(40)),
            // a decision's model, which no chat slot runs, by the book's id
            model(crate::decide::Model::ClefFlash.id(), 1_000, 0, 0, Some(2)),
            // an hour awake, and a day of a GB in R2
            usage(json!({ "kind": "awake", "instance": crate::price::INSTANCE, "ms": 3_600_000 }), None),
            usage(json!({ "kind": "storage", "class": "r2", "byte_hours": 24_000_000_000u64 }), Some(5)),
        ];
        let mut payer = Payer::on(Plan::Seat);
        let (quoted, total) = quote(&items, &payer.book.clone(), &models, &payer.status(), &counted());
        let rows = [
            (Usage::Key { key: "elevenlabs:character".into(), units: 200 }, 300),
            (Usage::Key { key: "elevenlabs:character".into(), units: 60_000 }, 1),
            (Usage::Key { key: "elevenlabs:music".into(), units: 1 }, 3),
            (Usage::Key { key: "perplexity:call".into(), units: 1 }, 7),
            (Usage::Key { key: "fal:flux-2-klein-9b".into(), units: 1 }, 40),
            (Usage::Key { key: "xai:tick".into(), units: 1_234_567_000 }, 5),
            (Usage::Key { key: "firecrawl:credit".into(), units: 5 }, 20),
            (Usage::Key { key: "google-places:photo".into(), units: 1 }, 10),
            (Usage::Tokens { model: cheap.clone(), input: 2_000, cached_input: 300, cache_write: 0, output: 500 }, 40),
            (Usage::Tokens { model: cheap.clone(), input: 2_000, cached_input: 300, cache_write: 0, output: 500 }, 40),
            (Usage::Tokens { model: crate::decide::Model::ClefFlash.id().into(), input: 1_000, cached_input: 0, cache_write: 0, output: 0 }, 2),
            (Usage::Awake { instance: crate::price::INSTANCE.into(), ms: 3_600_000 }, 1),
            (Usage::Storage { class: StorageClass::R2, byte_hours: 24_000_000_000 }, 5),
        ];
        let mut charged_all = 0;
        for ((q, (row, calls)), item) in quoted.iter().zip(&rows).zip(&items) {
            let charged = payer.charged(row, *calls);
            assert_eq!(q.charge_micros, Some(charged), "{item:?} is quoted what the ledger charged");
            assert_eq!((q.calls, q.unknown), (*calls, None), "{item:?}");
            assert!(charged > 0, "{item:?} costs something");
            charged_all += charged;
        }
        assert_eq!(total, charged_all, "the total is what the whole job was charged");
        // the names each was priced as: a route's name resolved to its model's id
        let names: Vec<_> = quoted.iter().map(|q| q.priced_as.clone().unwrap()).collect();
        assert_eq!(names, ["elevenlabs:character", "elevenlabs:character", "elevenlabs:music", "perplexity:call", "fal:flux-2-klein-9b", "xai:tick", "firecrawl:credit", "google-places:photo", cheap.as_str(), cheap.as_str(), crate::decide::Model::ClefFlash.id(), crate::price::INSTANCE, "storage"]);
        // FIN-443's example: 60,000 characters at $0.08 per 1,000 with the 50% margin
        assert_eq!(quoted[1].charge_micros, Some(7_200_000));
        assert_eq!(quoted[0].charge_micros, quoted[1].charge_micros, "300 clips of 200 characters cost what 60,000 do");
        // a Klein megapixel at $0.006, and a Grok call that cost $0.1234567, each with the margin
        assert_eq!((quoted[4].each_micros, quoted[5].each_micros), (Some(9_000), Some(185_186)));
    }

    /// Goal: the $200 seat's awake time is quoted at nothing within the
    /// hours its month includes, as its ledger charges it; its `eachMicros`
    /// is a call's charge past them (`SeatAwake::Bounded`). Waived whole
    /// (the `computer_per_agent` flag off), there is nothing past them: a
    /// call is quoted nothing, as before a computer per agent (decision
    /// 25). Method: the same hour on each seat.
    #[test]
    fn an_always_on_seats_awake_time_is_quoted_free_within_its_hours() {
        let hour = [usage(json!({ "kind": "awake", "instance": crate::price::INSTANCE, "ms": 3_600_000 }), None)];
        let models = Models::defaults();
        let each = 64_224 * 3 / 2;
        for (plan, seat_awake, quoted_each, charge) in [
            (Plan::Seat, crate::ledger::SeatAwake::Waived, each, each),
            (Plan::SeatAlwaysOn, crate::ledger::SeatAwake::Bounded, each, 0),
            (Plan::SeatAlwaysOn, crate::ledger::SeatAwake::Waived, 0, 0),
        ] {
            let mut payer = Payer::on(plan);
            payer.ledger.bind_seat_awake(seat_awake);
            let (quoted, total) = quote(&hour, &payer.book.clone(), &models, &payer.status(), &counted());
            let charged = payer.charged(&Usage::Awake { instance: crate::price::INSTANCE.into(), ms: 3_600_000 }, 1);
            assert_eq!((quoted[0].each_micros, total, charged), (Some(quoted_each), charge, charge), "{plan:?} {seat_awake:?}");
        }
    }

    /// Goal (Alex on #1537): a $200 seat's awake time is quoted against the
    /// hours its month still includes (the figure its ledger meters
    /// against), spent once across the whole quote: a seat that has used
    /// them all is quoted each hour; one with an hour and a half left is
    /// quoted the part past it, whether one item's calls cross the bound or
    /// its items do. Method: each quote, then the same rows metered on that
    /// ledger, a call a batch, in the quote's order, item by item.
    #[test]
    fn a_seats_awake_time_is_quoted_against_the_hours_it_has_left() {
        let models = Models::defaults();
        let hour = |calls| usage(json!({ "kind": "awake", "instance": crate::price::INSTANCE, "ms": crate::ledger::HOUR_MS }), calls);
        let row = Usage::Awake { instance: crate::price::INSTANCE.into(), ms: crate::ledger::HOUR_MS as u64 };
        let seat = crate::ledger::SEAT_AWAKE_INCLUDED_MS;
        let half = crate::ledger::HOUR_MS / 2;
        for (used, items, calls) in [
            // every included hour used: another hour is charged
            (seat, vec![hour(None)], vec![1]),
            // an hour and a half left: three hours, in one item's calls
            (seat - 3 * half, vec![hour(Some(3))], vec![3]),
            // and across two items
            (seat - 3 * half, vec![hour(None), hour(Some(2))], vec![1, 2]),
        ] {
            let mut payer = Payer::on(Plan::SeatAlwaysOn);
            payer.ledger.bind_seat_awake(crate::ledger::SeatAwake::Bounded);
            // six hours into the month, its rows its own month's
            payer.now = T0 + 6 * crate::ledger::HOUR_MS;
            payer.ledger.money.awake_waived_ms = used;
            let (quoted, total) = quote(&items, &payer.book.clone(), &models, &payer.status(), &counted());
            let charged: Vec<i64> = calls.iter().map(|c| payer.charged(&row, *c)).collect();
            assert!(charged.iter().sum::<i64>() > 0, "past the bound, charged");
            for (q, c) in quoted.iter().zip(&charged) {
                assert_eq!(q.charge_micros, Some(*c), "used {used}: {items:?} quoted what the ledger charged");
            }
            assert_eq!(total, charged.iter().sum::<i64>(), "used {used}: the quote's total");
            // the flag off (`SeatAwake::Waived`, master's before it): the
            // same seat's awake time is quoted and charged nothing, its
            // status naming no bound, whatever its head counted
            let mut waived = Payer::on(Plan::SeatAlwaysOn);
            waived.now = payer.now;
            waived.ledger.money.awake_waived_ms = used;
            assert_eq!(waived.status().awake, None, "no bound is told");
            let (quoted, total) = quote(&items, &waived.book.clone(), &models, &waived.status(), &counted());
            let charged: i64 = calls.iter().map(|c| waived.charged(&row, *c)).sum();
            assert_eq!((total, charged), (0, 0), "used {used}: waived whole");
            assert!(quoted.iter().all(|q| q.charge_micros == Some(0) && q.each_micros == Some(0)), "nothing a call, as before: {quoted:?}");
            assert_eq!(waived.ledger.money.awake_waived_ms, used, "and counted nowhere");
        }
    }

    /// Goal: what the book does not price is said so, never guessed, and
    /// counts nothing in the total. Method: a key the deployment does not
    /// offer, a part without its units, a model no slot runs and the book
    /// has not, the refused `high` tier, usages that are none, and a row
    /// past any one's charge, beside one priced item.
    #[test]
    fn an_unknown_item_is_said_so_and_counts_nothing() {
        let models = Models::defaults();
        let items = [
            key("perplexity", None, None),
            key("nope", None, Some(4)),
            key("elevenlabs:character", None, Some(4)),
            key("fal:flux-2-klein-9b", None, None),
            key("firecrawl:credit", None, None),
            model("gpt-nope", 10, 0, 10, None),
            model("high", 10, 0, 10, None),
            usage(json!({ "kind": "awake", "instance": "16vcpu-64gib", "ms": 1 }), None),
            usage(json!({ "kind": "spending", "micros": 5 }), None),
            usage(json!({ "kind": "key", "key": "two words", "units": 1 }), None),
            usage(json!({ "kind": "requests", "count": crate::price::QUANTITY_MAX + 1 }), None),
            key("elevenlabs:character", Some(crate::price::QUANTITY_MAX), None),
        ];
        let (quoted, total) = quote(&items, &book(), &models, &seat(), &counted());
        let why: Vec<_> = quoted.iter().map(|q| q.unknown).collect();
        use Unquoted::*;
        assert_eq!(why, [None, Some(NoPrice), Some(NoUnits), Some(NoUnits), Some(NoUnits), Some(NoPrice), Some(NoPrice), Some(NoPrice), Some(Invalid), Some(Invalid), Some(Invalid), Some(TooLarge)]);
        assert!(quoted[1..].iter().all(|q| q.charge_micros.is_none() && q.each_micros.is_none()), "{quoted:?}");
        assert_eq!(total, quoted[0].charge_micros.unwrap(), "only the priced item counts");
        assert_eq!((quoted[1].calls, quoted[2].priced_as.as_deref()), (4, Some("elevenlabs:character")), "it says what was asked");
        // a deployment that offers no ElevenLabs prices none of it: its unit unknown too
        let (bare, _) = quote(&[key("elevenlabs:character", Some(200), None)], &PriceBook::defaults(), &models, &seat(), &counted());
        assert_eq!(bare[0].unknown, Some(NoPrice));
    }

    /// Invalid: too many items, or calls out of bounds, are refused whole;
    /// none and the bounds themselves pass.
    #[test]
    fn a_quotes_bounds() {
        assert_eq!(check(&[]), Ok(()), "a quote of nothing reads the ledger alone");
        let one = key("perplexity", None, Some(QUOTE_CALLS_MAX));
        assert_eq!(check(&vec![one.clone(); QUOTE_ITEMS_MAX]), Ok(()));
        assert_eq!(check(&vec![one; QUOTE_ITEMS_MAX + 1]), Err(QuoteFault::TooMany));
        for calls in [0, QUOTE_CALLS_MAX + 1] {
            assert_eq!(check(&[key("perplexity", None, Some(calls))]), Err(QuoteFault::Calls), "{calls}");
            assert_eq!(check(&[model("cheap", 1, 0, 1, Some(calls))]), Err(QuoteFault::Calls));
            assert_eq!(check(&[usage(json!({ "kind": "requests", "count": 1 }), Some(calls))]), Err(QuoteFault::Calls));
        }
        // the largest quote's total fits: every item its most calls of the dearest row
        let dearest = PriceBook { keys: vec![KeyPrice { key: "dear".into(), micros: CHARGE_MAX * 2 / 3, per: 1 }], ..PriceBook::defaults() };
        let (quoted, total) = quote(&vec![key("dear", None, Some(QUOTE_CALLS_MAX)); QUOTE_ITEMS_MAX], &dearest, &Models::defaults(), &seat(), &[]);
        assert!(quoted.iter().all(|q| q.unknown.is_none()), "{:?}", quoted[0]);
        assert_eq!(total, QUOTE_ITEMS_MAX as i64 * QUOTE_CALLS_MAX as i64 * quoted[0].each_micros.unwrap());
    }
}
