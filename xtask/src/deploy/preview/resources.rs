//! Only a newly allocated branch whose entire inventory was empty can be
//! retired. Compare cloud identities, never a substring of a resource name.
use super::super::Names;
use crate::cloudflare::{errors, Api};
use anyhow::{ensure, Context, Result};
use reqwest::Method;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) type Inventory = BTreeMap<String, String>;

fn get(api: &Api, path: &str) -> Result<Option<Value>> {
    let (status, body) = api.call(Method::GET, path, None).map_err(anyhow::Error::msg)?;
    if status == 404 && body["errors"].as_array().is_some_and(|a| !a.is_empty()) {
        return Ok(None);
    }
    ensure!(status == 200 && body["success"] == true, "reading {path}: {}", errors(status, &body));
    Ok(Some(body["result"].clone()))
}

// The cleaner has no HTTP route or object bindings. Ask Cloudflare for
// the live Worker's release variable without exposing its settings.
pub(super) fn verify_cleaner(api: &Api, n: &Names, expected: Option<&str>) -> Result<()> {
    let settings = get(api, &format!("/workers/scripts/{}/settings", n.cleaner))?.context("missing cleaner Worker")?;
    check_cleaner(&settings, expected)
}

fn check_cleaner(settings: &Value, expected: Option<&str>) -> Result<()> {
    // The legacy deployer publishes a cleaner with no release variable.
    // Still require its live settings and reject any stale modern binding.
    let mut ids = settings["bindings"].as_array().context("missing cleaner bindings")?.iter()
        .filter(|b| b["name"] == "FRAGMENT_DEPLOY_ID");
    let binding = ids.next();
    ensure!(ids.next().is_none() && match expected {
        Some(id) => binding.is_some_and(|b| b["type"] == "plain_text" && b["text"] == id),
        None => binding.is_none(),
    }, "unexpected cleaner release");
    Ok(())
}

fn id(row: &Value, field: &str) -> Result<String> {
    let value = row[field].as_str().context("missing resource identifier")?;
    ensure!(!value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "unexpected Cloudflare identifier");
    Ok(value.to_owned())
}

fn queue(api: &Api, name: &str) -> Result<Option<Value>> {
    let rows = get(api, &format!("/queues?name={name}"))?.context("missing queue list")?;
    let mut hits = rows.as_array().context("expected queues")?.iter().filter(|q| q["queue_name"] == name);
    let hit = hits.next().cloned();
    ensure!(hits.next().is_none(), "ambiguous queue");
    Ok(hit)
}

pub(super) fn inventory(api: &Api, n: &Names, containers: bool) -> Result<Inventory> {
    let mut out = Inventory::new();
    let zones = api.zone_read(&format!("/zones?name={}&account.id={}", n.suffix, api.account))?;
    let zone = id(&zones[0], "id")?;
    ensure!(zones[0]["name"] == n.suffix && zones[0]["account"]["id"] == api.account, "wrong dev zone");
    let routes = api.zone_read(&format!("/zones/{zone}/workers/routes"))?;
    for route in routes.as_array().context("expected routes")? {
        if n.routes.iter().any(|r| route["pattern"] == r.pattern) {
            ensure!(route["script"] == n.cell, "route owned by another Worker");
            out.insert(format!("route:{}", route["pattern"]), id(route, "id")?);
        }
    }
    for script in [&n.cell, &n.admin, &n.cleaner] {
        if let Some(data) = get(api, &format!("/workers/scripts/{script}/deployments"))? {
            out.insert(format!("worker:{script}"), id(&data["deployments"][0], "id")?);
            let service = get(api, &format!("/workers/services/{script}"))?.context("missing Worker service")?;
            out.insert(format!("service:{script}"), service["created_on"].as_str().context("missing Worker creation time")?.to_owned());
            if containers && script == &n.cell {
                let settings = get(api, &format!("/workers/scripts/{script}/settings"))?.context("missing Worker settings")?;
                for binding in settings["bindings"].as_array().context("missing Worker bindings")? {
                    if binding["type"] == "durable_object_namespace" && matches!(binding["class_name"].as_str(), Some("Computer" | super::super::DOOR_CLASS)) {
                        let ns = id(binding, "namespace_id")?;
                        if let Some(app) = get(api, &format!("/containers/applications/{ns}"))? {
                            ensure!(app["durable_objects"]["namespace_id"] == ns && app["scheduling_policy"] == "durable_object", "unexpected container owner");
                            out.insert(format!("app:{ns}"), id(&app, "id")?);
                        }
                    }
                }
            }
        }
    }
    for name in [&n.deliveries, &n.dead, &n.ledger] {
        if let Some(row) = queue(api, name)? {
            out.insert(format!("queue:{name}"), id(&row, "queue_id")?);
        }
    }
    if let Some(job) = get(api, &format!("/workflows/{}", n.jobs))? {
        ensure!(job["name"] == n.jobs && job["script_name"] == n.cell, "unexpected workflow owner");
        out.insert("workflow".into(), id(&job, "id")?);
    }
    if let Some(bucket) = get(api, &format!("/r2/buckets/{}", n.bucket))? {
        ensure!(bucket["name"] == n.bucket, "wrong bucket");
        out.insert("bucket".into(), bucket["creation_date"].as_str().context("missing bucket creation time")?.to_owned());
    }
    Ok(out)
}

// Stable resources must survive a sync with the same remote identity.
// Deployments change their version ID but not the Worker's creation time.
// New allocations are possible only during the initial deployment, whose
// entire namespace was checked for absence before recording the intent.
pub(super) fn reconcile(previous: &Inventory, now: &Inventory, initial: bool, rolling: bool) -> Result<()> {
    for (key, value) in previous {
        // Wrangler recreates route IDs on a rollout. inventory already
        // checked the exact pattern and owning script in the configured zone.
        // The service creation time below must still match.
        let version = key.strip_prefix("worker:").is_some_and(|name| previous.contains_key(&format!("service:{name}")));
        if rolling && (version || key.starts_with("route:")) {
            ensure!(now.contains_key(key), "missing Worker or route: {key}");
        } else {
            ensure!(now.get(key) == Some(value), "resource disappeared or was replaced: {key}");
        }
    }
    for key in now.keys().filter(|key| !previous.contains_key(*key)) {
        let service = key.strip_prefix("service:").is_some_and(|name| {
            let worker = format!("worker:{name}");
            previous.contains_key(&worker) && previous.get(&worker) == now.get(&worker)
        });
        ensure!(service || (initial && rolling), "unexpected resource before deployment: {key}");
    }
    Ok(())
}

// A retry may have fewer resources. A new ID or an additional resource
// means we no longer know what we would remove.
fn subset(owned: &Inventory, live: &Inventory) -> Result<()> {
    for (key, value) in live {
        ensure!(owned.get(key) == Some(value), "unexpected resource or changed owner: {key}");
    }
    Ok(())
}

fn remove(api: &Api, path: &str) -> Result<()> {
    let (status, body) = api.call(Method::DELETE, path, None).map_err(anyhow::Error::msg)?;
    ensure!(status == 204 || (status == 200 && body["success"] == true), "Cloudflare deletion: {}", errors(status, &body));
    Ok(())
}

fn queue_consumers(row: &Value, cell: &str) -> Result<Vec<String>> {
    for field in ["producers", "consumers"] {
        let rows = row[field].as_array().context("incomplete queue details")?;
        ensure!(
            rows.len() as u64 == row[format!("{field}_total_count")].as_u64().context("missing queue totals")?
                && rows.iter().all(|r| r["type"] == "worker" && r["script"] == cell),
            "queue in use outside the scenario"
        );
    }
    row["consumers"].as_array().unwrap().iter().map(|c| id(c, "consumer_id")).collect()
}

fn object_path(bucket: &str, key: &str) -> Result<String> {
    ensure!(!key.is_empty() && key != "." && key != "..", "ambiguous object key");
    let mut url = reqwest::Url::parse("https://api.cloudflare.com/")?;
    url.path_segments_mut().unwrap().extend(["r2", "buckets", bucket, "objects", key]);
    Ok(url.path().to_owned())
}

fn empty(api: &Api, n: &Names, created: &str) -> Result<()> {
    let path = format!("/r2/buckets/{}", n.bucket);
    let mut previous = None;
    loop {
        let Some(bucket) = get(api, &path)? else { return Ok(()) };
        ensure!(bucket["creation_date"] == created, "bucket was replaced");
        let page = get(api, &format!("{path}/objects"))?.context("missing object list")?;
        let objects = page.as_array().context("expected objects")?;
        if objects.is_empty() {
            break;
        }
        ensure!(previous.as_ref() != Some(&page), "bucket still has the same objects. Retry teardown");
        for object in objects {
            let key = object["key"].as_str().context("missing object key")?;
            remove(api, &object_path(&n.bucket, key)?)?;
        }
        previous = Some(page);
    }
    remove(api, &path)
}

// After deleting a Worker a namespace or an application may still be
// draining. Do not release the branch's claim until both have gone.
fn check_namespaces(api: &Api, n: &Names) -> Result<()> {
    for page in 1u64.. {
        let path = format!("/workers/durable_objects/namespaces?per_page=100&page={page}");
        let (status, body) = api.call(Method::GET, &path, None).map_err(anyhow::Error::msg)?;
        ensure!(status == 200 && body["success"] == true, "reading Durable Object namespaces: {}", errors(status, &body));
        let rows = body["result"].as_array().context("missing Durable Object namespaces")?;
        ensure!(
            !rows.iter().any(|r| r["script"] == n.cell || r["script"] == n.admin || r["script"] == n.cleaner),
            "a scenario namespace is still present. Retry teardown"
        );
        let info = &body["result_info"];
        ensure!(info["page"] == page, "unexpected namespace page");
        let size = info["per_page"].as_u64().filter(|v| *v > 0).context("missing page size")?;
        if size * page >= info["total_count"].as_u64().context("missing namespace total")? {
            break;
        }
    }
    Ok(())
}

fn application(api: &Api, namespace: &str, expected: &str) -> Result<bool> {
    let Some(app) = get(api, &format!("/containers/applications/{expected}"))? else { return Ok(false) };
    ensure!(
        app["durable_objects"]["namespace_id"] == namespace && app["scheduling_policy"] == "durable_object" && app["id"] == expected,
        "container application changed owner"
    );
    Ok(true)
}

// The admin binds this cell's Durable Objects, and the cell binds ADMIN.
// Only break that specific cycle. No other Worker gets a forced delete.
fn internal_admin_link(references: &Value, cell: &str) -> Result<bool> {
    let Some(incoming) = references["services"]["incoming"].as_array() else { return Ok(false) };
    if incoming.is_empty() {
        return Ok(false);
    }
    ensure!(
        incoming.len() == 1
            && incoming[0]["service"] == cell
            && references.as_object().is_some_and(|r| r.keys().all(|k| matches!(k.as_str(), "services" | "domains")))
            && references["domains"].as_array().is_none_or(|a| a.is_empty()),
        "admin Worker has outside dependents"
    );
    Ok(true)
}

pub(super) fn teardown(api: &Api, n: &Names, owned: &Inventory, dry: bool, containers: bool) -> Result<usize> {
    let live = inventory(api, n, containers)?;
    let mut recorded = owned.clone();
    for (key, stamp) in &live {
        if let Some(script) = key.strip_prefix("service:") {
            let version = format!("worker:{script}");
            if owned.contains_key(&version) && live.get(&version) == owned.get(&version) {
                recorded.entry(key.clone()).or_insert_with(|| stamp.clone());
            }
        }
    }
    subset(&recorded, &live)?;
    let admin_cycle = if live.contains_key(&format!("worker:{}", n.admin)) && live.contains_key(&format!("worker:{}", n.cell)) {
        let deps = get(api, &format!("/workers/scripts/{}/references", n.admin))?.context("missing admin Worker references")?;
        internal_admin_link(&deps, &n.cell)?
    } else {
        false
    };
    let mut consumers = vec![];
    let mut queues = vec![];
    for name in [&n.deliveries, &n.ledger, &n.dead] {
        if let Some(q) = queue(api, name)? {
            let qid = id(&q, "queue_id")?;
            ensure!(owned.get(&format!("queue:{name}")) == Some(&qid), "queue changed owner");
            for consumer in queue_consumers(&q, &n.cell)? {
                consumers.push(format!("/queues/{qid}/consumers/{consumer}"));
            }
            queues.push(format!("/queues/{qid}"));
        }
    }
    let apps: Vec<_> = owned.iter().filter_map(|(key, id)| key.strip_prefix("app:").map(|ns| (ns, id))).collect();
    for &(ns, app) in &apps {
        application(api, ns, app)?;
    }
    if dry {
        return Ok(live.keys().filter(|k| !k.starts_with("service:")).count());
    }
    let worker = |name: &str| -> Result<()> {
        if let Some(row) = get(api, &format!("/workers/scripts/{name}/deployments"))? {
            ensure!(owned.get(&format!("worker:{name}")) == Some(&id(&row["deployments"][0], "id")?), "Worker changed during teardown");
            let query = if name == n.admin && admin_cycle { "?force=true" } else { "" };
            remove(api, &format!("/workers/scripts/{name}{query}"))?;
        }
        Ok(())
    };
    worker(&n.admin)?;
    for path in consumers {
        remove(api, &path)?;
    }
    worker(&n.cell)?;
    worker(&n.cleaner)?;
    for &(ns, app) in &apps {
        if application(api, ns, app)? {
            remove(api, &format!("/containers/applications/{app}"))?;
        }
    }
    let path = format!("/workflows/{}", n.jobs);
    if let Some(row) = get(api, &path)? {
        ensure!(owned.get("workflow") == Some(&id(&row, "id")?) && row["script_name"] == n.cell, "workflow changed owner");
        remove(api, &path)?;
    }
    for path in queues {
        remove(api, &path)?;
    }
    if let Some(created) = owned.get("bucket") {
        empty(api, n, created)?;
    }
    for (ns, app) in apps {
        ensure!(!application(api, ns, app)?, "container still present. Retry teardown");
    }
    ensure!(inventory(api, n, containers)?.is_empty(), "Cloudflare resources still present. Retry teardown");
    check_namespaces(api, n)?;
    Ok(live.keys().filter(|k| !k.starts_with("service:")).count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cleaner_settings_distinguish_legacy_from_a_missing_or_stale_release() {
        let legacy = serde_json::json!({"bindings":[{"type":"r2_bucket","name":"BLOBS"}]});
        let modern = serde_json::json!({"bindings":[{"type":"plain_text","name":"FRAGMENT_DEPLOY_ID","text":"current"}]});
        assert!(check_cleaner(&legacy, None).is_ok());
        assert!(check_cleaner(&legacy, Some("current")).is_err());
        assert!(check_cleaner(&modern, Some("current")).is_ok());
        assert!(check_cleaner(&modern, Some("other")).is_err());
        assert!(check_cleaner(&modern, None).is_err());
        assert!(check_cleaner(&Value::Null, None).is_err());
    }

    #[test]
    fn sync_never_inherits_replaced_storage_or_workers() {
        let old = Inventory::from([("bucket".into(), "created".into()), ("worker:w".into(), "v1".into()), ("service:w".into(), "time".into())]);
        let mut next = old.clone();
        next.insert("worker:w".into(), "v2".into());
        assert!(reconcile(&old, &next, false, false).is_err());
        reconcile(&old, &next, false, true).unwrap();
        next.insert("bucket".into(), "replaced".into());
        assert!(reconcile(&old, &next, false, true).is_err());
        next = old.clone();
        next.insert("service:w".into(), "replaced".into());
        assert!(reconcile(&old, &next, false, true).is_err());
        next = old.clone();
        next.insert("queue:alien".into(), "xyz".into());
        assert!(reconcile(&old, &next, false, true).is_err());
        assert!(reconcile(&Inventory::new(), &next, true, false).is_err());
        reconcile(&Inventory::new(), &next, true, true).unwrap();
    }

    #[test]
    fn only_break_the_admin_link_from_our_cell() {
        let deps = json!({"services":{"incoming":[{"service":"cell"}]},"domains":[]});
        assert!(internal_admin_link(&deps, "cell").unwrap());
        assert!(internal_admin_link(&deps, "another").is_err());
        assert!(!internal_admin_link(&json!({}), "cell").unwrap());
        let both = json!({"services":{"incoming":[{"service":"cell"},{"service":"another"}]}});
        assert!(internal_admin_link(&both, "cell").is_err());
    }

    #[test]
    fn a_route_id_can_rotate_only_on_rollout_for_the_same_pattern() {
        let old = Inventory::from([("route:mine".into(), "id1".into())]);
        let next = Inventory::from([("route:mine".into(), "id2".into())]);
        assert!(reconcile(&old, &next, false, false).is_err());
        assert!(subset(&old, &next).is_err());
        reconcile(&old, &next, false, true).unwrap();
        assert!(reconcile(&old, &Inventory::new(), false, true).is_err());
    }

    #[test]
    fn retirement_resumes_without_adopting_replacements() {
        let all = Inventory::from([("bucket".into(), "time".into()), ("worker:w".into(), "old".into())]);
        let mut remaining = all.clone();
        remaining.remove("bucket");
        subset(&all, &remaining).unwrap();
        subset(&all, &Inventory::new()).unwrap();
        assert!(subset(&remaining, &all).is_err());
        remaining.insert("worker:w".into(), "new".into());
        assert!(subset(&all, &remaining).is_err());
    }

    #[test]
    fn queues_must_only_be_used_by_the_recorded_worker() {
        let mut q =
            json!({"producers":[],"producers_total_count":0,"consumers":[{"type":"worker","script":"test","consumer_id":"abc"}],"consumers_total_count":1});
        assert_eq!(queue_consumers(&q, "test").unwrap(), ["abc"]);
        assert!(queue_consumers(&q, "other").is_err());
        q["producers_total_count"] = json!(1);
        assert!(queue_consumers(&q, "test").is_err());
    }

    #[test]
    fn keys_are_one_path_segment() {
        assert_eq!(object_path("test", "a/b?#%").unwrap(), "/r2/buckets/test/objects/a%2Fb%3F%23%25");
        for bad in ["", ".", ".."] {
            assert!(object_path("test", bad).is_err());
        }
    }
}
