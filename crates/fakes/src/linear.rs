//! Fake Linear GraphQL API (`POST /graphql` on `api.linear.app`), mounted on
//! `Upstream` for the FIN-1122 Linear Board Chute e2e lane.
//!
//! Supports read-only GraphQL queries (`ListLinearTargets`, `ListLinearIssues`,
//! `ListLinearDocuments`), rejects any GraphQL `mutation` with 403, enforces
//! `Authorization: Bearer ...`, filters by team/project + `updatedAt.gte`,
//! paginates with `first`/`after`, and lets tests mutate issues between syncs.
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::http::{Handler, Request, Response};

struct State {
    teams: Vec<Value>,
    projects: Vec<Value>,
    issues: Vec<Value>,
    documents: Vec<Value>,
    seen_queries: Vec<String>,
    mutation_count: usize,
}

#[derive(Clone)]
pub struct Linear {
    state: Arc<Mutex<State>>,
}

impl Default for Linear {
    fn default() -> Self {
        Self::new()
    }
}

impl Linear {
    pub fn new() -> Self {
        let team_biz = json!({ "id": "team-biz", "key": "BIZ", "name": "Finite Support" });
        let team_ops = json!({ "id": "team-ops", "key": "OPS", "name": "Internal Ops" });
        let proj_sup = json!({
            "id": "proj-sup",
            "name": "Support Queue",
            "slugId": "support-queue",
            "state": "started",
            "teams": { "nodes": [team_biz] }
        });
        let proj_ops = json!({
            "id": "proj-ops",
            "name": "Ops Internal",
            "slugId": "ops-internal",
            "state": "started",
            "teams": { "nodes": [team_ops] }
        });

        let issues = vec![
            json!({
                "id": "iss-biz-72",
                "identifier": "BIZ-72",
                "title": "Billing invoice PDF download fails",
                "url": "https://linear.app/finite/issue/BIZ-72",
                "description": "Initial report v1: customer sees token amber_linear_v1_stale on billing download.",
                "priority": 2,
                "priorityLabel": "High",
                "createdAt": "2026-12-06T09:00:00.000Z",
                "updatedAt": "2026-12-07T10:00:00.000Z",
                "dueDate": "2026-12-10",
                "state": { "name": "In Progress", "type": "started" },
                "team": team_biz,
                "project": { "id": "proj-sup", "name": "Support Queue", "slugId": "support-queue" },
                "assignee": { "name": "Ada Lovelace", "email": "ada@finite.chat" },
                "labels": { "nodes": [{ "name": "billing" }, { "name": "support" }] },
                "comments": {
                    "nodes": [
                        {
                            "id": "c-72-1",
                            "body": "Reproduced on Stripe receipt link.",
                            "createdAt": "2026-12-07T09:30:00.000Z",
                            "updatedAt": "2026-12-07T09:30:00.000Z",
                            "url": "https://linear.app/finite/issue/BIZ-72#comment-1",
                            "user": { "name": "Ada Lovelace", "email": "ada@finite.chat" }
                        }
                    ]
                }
            }),
            json!({
                "id": "iss-biz-73",
                "identifier": "BIZ-73",
                "title": "SSO callback redirect loop",
                "url": "https://linear.app/finite/issue/BIZ-73",
                "description": "Enterprise workspace hits redirect loop after IdP sign-in.",
                "priority": 1,
                "priorityLabel": "Urgent",
                "createdAt": "2026-12-07T08:00:00.000Z",
                "updatedAt": "2026-12-07T11:00:00.000Z",
                "dueDate": null,
                "state": { "name": "Todo", "type": "unstarted" },
                "team": team_biz,
                "project": { "id": "proj-sup", "name": "Support Queue", "slugId": "support-queue" },
                "assignee": null,
                "labels": { "nodes": [{ "name": "auth" }] },
                "comments": { "nodes": [] }
            }),
            // Out-of-scope team issue: must NOT be captured when BIZ is selected.
            json!({
                "id": "iss-ops-1",
                "identifier": "OPS-1",
                "title": "Private ops server rotation",
                "url": "https://linear.app/finite/issue/OPS-1",
                "description": "Secret ops_excluded_token must never enter support brain.",
                "priority": 3,
                "priorityLabel": "Medium",
                "createdAt": "2026-12-07T07:00:00.000Z",
                "updatedAt": "2026-12-07T11:30:00.000Z",
                "dueDate": null,
                "state": { "name": "Todo", "type": "unstarted" },
                "team": team_ops,
                "project": { "id": "proj-ops", "name": "Ops Internal", "slugId": "ops-internal" },
                "assignee": null,
                "labels": { "nodes": [] },
                "comments": { "nodes": [] }
            }),
        ];

        let documents = vec![
            json!({
                "id": "doc-biz-runbook",
                "title": "Customer Support Escalation Runbook",
                "slugId": "customer-support-escalation-runbook",
                "url": "https://linear.app/finite/document/customer-support-escalation-runbook",
                "content": "## Escalation\n\nCheck billing logs before paging on-call. Keyword: cobalt_runbook_doc.",
                "createdAt": "2026-12-05T10:00:00.000Z",
                "updatedAt": "2026-12-07T09:00:00.000Z",
                "creator": { "name": "Ada Lovelace", "email": "ada@finite.chat" },
                "project": { "id": "proj-sup", "name": "Support Queue", "slugId": "support-queue", "teamIds": ["team-biz"] }
            }),
            json!({
                "id": "doc-ops-secret",
                "title": "Ops Key Procedure",
                "slugId": "ops-key-procedure",
                "url": "https://linear.app/finite/document/ops-key-procedure",
                "content": "Excluded ops doc token ops_doc_excluded.",
                "createdAt": "2026-12-05T10:00:00.000Z",
                "updatedAt": "2026-12-07T09:00:00.000Z",
                "creator": { "name": "Ops Bot", "email": "ops@finite.chat" },
                "project": { "id": "proj-ops", "name": "Ops Internal", "slugId": "ops-internal", "teamIds": ["team-ops"] }
            }),
        ];

        Self {
            state: Arc::new(Mutex::new(State {
                teams: vec![team_biz, team_ops],
                projects: vec![proj_sup, proj_ops],
                issues,
                documents,
                seen_queries: Vec::new(),
                mutation_count: 0,
            })),
        }
    }

    pub fn update_issue(&self, identifier: &str, description: &str, comment_body: Option<&str>, updated_at: &str) {
        let mut st = self.state.lock().expect("linear state");
        if let Some(iss) = st.issues.iter_mut().find(|i| i["identifier"] == identifier) {
            iss["description"] = json!(description);
            iss["updatedAt"] = json!(updated_at);
            iss["state"] = json!({ "name": "Done", "type": "completed" });
            if let Some(body) = comment_body {
                if let Some(nodes) = iss["comments"]["nodes"].as_array_mut() {
                    nodes.push(json!({
                        "id": format!("c-upd-{}", nodes.len() + 1),
                        "body": body,
                        "createdAt": updated_at,
                        "updatedAt": updated_at,
                        "url": format!("https://linear.app/finite/issue/{identifier}#comment-upd"),
                        "user": { "name": "Ada Lovelace", "email": "ada@finite.chat" }
                    }));
                }
            }
        }
    }

    pub fn add_issue(&self, issue: Value) {
        let mut st = self.state.lock().expect("linear state");
        st.issues.push(issue);
    }

    /// Replaces the fake's issues and documents atomically, returning the
    /// previous `(issues, documents)` so a lane can isolate its scenario and
    /// restore the default fixtures when done.
    pub fn replace_fixtures(&self, issues: Vec<Value>, documents: Vec<Value>) -> (Vec<Value>, Vec<Value>) {
        let mut st = self.state.lock().expect("linear state");
        let prev_issues = std::mem::replace(&mut st.issues, issues);
        let prev_docs = std::mem::replace(&mut st.documents, documents);
        (prev_issues, prev_docs)
    }

    /// Applies top-level field updates from `patch` (e.g. `priority`,
    /// `priorityLabel`, `description`, `state`, `updatedAt`) to an issue and
    /// optionally appends a comment.
    pub fn update_issue_fields(&self, identifier: &str, patch: Value, comment_body: Option<&str>) {
        let mut st = self.state.lock().expect("linear state");
        if let Some(iss) = st.issues.iter_mut().find(|i| i["identifier"] == identifier) {
            if let (Some(dst), Some(src)) = (iss.as_object_mut(), patch.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            }
            if let Some(body) = comment_body {
                let updated_at = iss["updatedAt"].as_str().unwrap_or("2026-12-07T14:00:00.000Z").to_string();
                if let Some(nodes) = iss["comments"]["nodes"].as_array_mut() {
                    nodes.push(json!({
                        "id": format!("c-upd-{}", nodes.len() + 1),
                        "body": body,
                        "createdAt": updated_at,
                        "updatedAt": updated_at,
                        "url": format!("https://linear.app/finite/issue/{identifier}#comment-upd"),
                        "user": { "name": "Ada Lovelace", "email": "ada@finite.chat" }
                    }));
                }
            }
        }
    }

    pub fn seen_queries(&self) -> Vec<String> {
        self.state.lock().expect("linear state").seen_queries.clone()
    }

    pub fn mutation_count(&self) -> usize {
        self.state.lock().expect("linear state").mutation_count
    }

    pub fn handler(&self) -> Handler {
        let state = Arc::clone(&self.state);
        Arc::new(move |req: &Request| {
            let auth = req.header("authorization").unwrap_or_default();
            if !auth.starts_with("Bearer ") || auth.trim_start_matches("Bearer ").trim().is_empty() {
                return Response::json(
                    401,
                    &json!({ "errors": [{ "message": "Authentication required", "extensions": { "code": "AUTHENTICATION_ERROR" } }] }),
                );
            }
            if req.method != "POST" || req.path != "/graphql" {
                return Response::json(404, &json!({ "errors": [{ "message": "not found" }] }));
            }
            let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
                return Response::json(400, &json!({ "errors": [{ "message": "invalid JSON body" }] }));
            };
            let query = body["query"].as_str().unwrap_or("");
            let vars = &body["variables"];
            let mut st = state.lock().expect("linear state");
            st.seen_queries.push(query.to_string());

            let trimmed = query.trim_start();
            if trimmed.starts_with("mutation") || trimmed.starts_with("subscription") {
                st.mutation_count += 1;
                return Response::json(
                    403,
                    &json!({ "errors": [{ "message": "Read-only Linear fake refuses mutations", "extensions": { "code": "FORBIDDEN" } }] }),
                );
            }

            if query.contains("ListLinearTargets") {
                return Response::json(
                    200,
                    &json!({
                        "data": {
                            "viewer": { "id": "usr-ada", "name": "Ada Lovelace", "email": "ada@finite.chat" },
                            "organization": { "id": "org-finite", "name": "Finite", "urlKey": "finite" },
                            "teams": { "nodes": st.teams },
                            "projects": { "nodes": st.projects }
                        }
                    }),
                );
            }

            if query.contains("ListLinearIssues") {
                let filter = &vars["filter"];
                let team_eq = filter["team"]["id"]["eq"].as_str();
                let proj_eq = filter["project"]["id"]["eq"].as_str();
                let gte = filter["updatedAt"]["gte"].as_str();
                let first = vars["first"].as_u64().unwrap_or(16).clamp(1, 50) as usize;
                let offset = vars["after"]
                    .as_str()
                    .and_then(|c| c.strip_prefix("cur-"))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(0);

                let mut matched: Vec<Value> = st
                    .issues
                    .iter()
                    .filter(|i| team_eq.is_none_or(|t| i["team"]["id"].as_str() == Some(t)))
                    .filter(|i| proj_eq.is_none_or(|p| i["project"]["id"].as_str() == Some(p)))
                    .filter(|i| gte.is_none_or(|s| i["updatedAt"].as_str().is_some_and(|u| u >= s)))
                    .cloned()
                    .collect();
                matched.sort_by(|a, b| {
                    b["updatedAt"]
                        .as_str()
                        .cmp(&a["updatedAt"].as_str())
                        .then_with(|| a["identifier"].as_str().cmp(&b["identifier"].as_str()))
                });
                let total = matched.len();
                let slice: Vec<Value> = matched.into_iter().skip(offset).take(first).collect();
                let next_offset = offset + slice.len();
                let has_next = next_offset < total;
                return Response::json(
                    200,
                    &json!({
                        "data": {
                            "issues": {
                                "nodes": slice,
                                "pageInfo": {
                                    "hasNextPage": has_next,
                                    "endCursor": if has_next { json!(format!("cur-{next_offset}")) } else { Value::Null }
                                }
                            }
                        }
                    }),
                );
            }

            if query.contains("ListLinearDocuments") {
                let filter = &vars["filter"];
                let proj_eq = filter["project"]["id"]["eq"].as_str();
                let team_eq = filter["project"]["accessibleTeams"]["some"]["id"]["eq"].as_str();
                let gte = filter["updatedAt"]["gte"].as_str();
                let first = vars["first"].as_u64().unwrap_or(16).clamp(1, 50) as usize;
                let offset = vars["after"]
                    .as_str()
                    .and_then(|c| c.strip_prefix("cur-"))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(0);

                let mut matched: Vec<Value> = st
                    .documents
                    .iter()
                    .filter(|d| proj_eq.is_none_or(|p| d["project"]["id"].as_str() == Some(p)))
                    .filter(|d| {
                        team_eq.is_none_or(|t| {
                            d["project"]["teamIds"]
                                .as_array()
                                .is_some_and(|arr| arr.iter().any(|x| x.as_str() == Some(t)))
                        })
                    })
                    .filter(|d| gte.is_none_or(|s| d["updatedAt"].as_str().is_some_and(|u| u >= s)))
                    .cloned()
                    .collect();
                matched.sort_by(|a, b| {
                    b["updatedAt"]
                        .as_str()
                        .cmp(&a["updatedAt"].as_str())
                        .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
                });
                let total = matched.len();
                let slice: Vec<Value> = matched.into_iter().skip(offset).take(first).collect();
                let next_offset = offset + slice.len();
                let has_next = next_offset < total;
                return Response::json(
                    200,
                    &json!({
                        "data": {
                            "documents": {
                                "nodes": slice,
                                "pageInfo": {
                                    "hasNextPage": has_next,
                                    "endCursor": if has_next { json!(format!("cur-{next_offset}")) } else { Value::Null }
                                }
                            }
                        }
                    }),
                );
            }

            Response::json(400, &json!({ "errors": [{ "message": format!("unsupported fake Linear query: {query}") }] }))
        })
    }
}
