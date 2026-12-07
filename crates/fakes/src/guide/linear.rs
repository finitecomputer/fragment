//! Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
//!
//! A fictional Linear workspace for the dev stack's guide providers
//! (`FRAGMENT_DEV_GUIDE_PROVIDERS`): `api.linear.app`'s GraphQL endpoint,
//! `POST /graphql`, answering the documents the linear-finite skill sends:
//! the viewer and organization, teams, issues by filter (assignee `isMe`,
//! team key, state name), full-text search, one issue by identifier or id
//! with its comments, projects, and the changes `issueCreate`,
//! `issueUpdate` and `commentCreate`.
//!
//! One team, "Garden Club" (`GAR`), six issues, one project, "Spring
//! Planting", and the states Todo, In Progress and Done. It is not a
//! GraphQL engine: a document is read for the top-level fields it names,
//! and each is answered with every field the fake has (a superset of what
//! the document asked for), as JSON under `data`.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::days;
use crate::http::{Handler, Request, Response};

const TEAM_ID: &str = "7c0f4a10-5b1e-4f6a-9a31-0000000000a1";
const VIEWER_ID: &str = "3d9e2b70-1c44-4e0b-8a52-0000000000b1";
const PROJECT_ID: &str = "a5b6c7d8-0000-4000-8000-0000000000c1";
const STATES: [(&str, &str, &str); 3] = [
    ("e1000000-0000-4000-8000-000000000001", "Todo", "unstarted"),
    ("e1000000-0000-4000-8000-000000000002", "In Progress", "started"),
    ("e1000000-0000-4000-8000-000000000003", "Done", "completed"),
];

struct State {
    issues: Vec<Value>,
    comments: Vec<Value>,
    next_number: u64,
    next_comment: u64,
}

#[derive(Clone)]
pub struct Linear {
    state: Arc<Mutex<State>>,
}

fn viewer() -> Value {
    json!({ "id": VIEWER_ID, "name": "Robin Hale", "displayName": "robin", "email": "robin@example.com", "active": true, "admin": true })
}

fn other(name: &str, email: &str, n: u8) -> Value {
    json!({ "id": format!("3d9e2b70-1c44-4e0b-8a52-0000000000b{n}"), "name": name, "displayName": name.split(' ').next().unwrap_or("").to_lowercase(), "email": email })
}

fn state_value(name: &str) -> Value {
    let (id, name, kind) = STATES.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(name)).copied().unwrap_or(STATES[0]);
    json!({ "id": id, "name": name, "type": kind })
}

fn priority_label(priority: usize) -> &'static str {
    ["No priority", "Urgent", "High", "Medium", "Low"][priority.min(4)]
}

fn team() -> Value {
    let states: Vec<Value> = STATES.iter().map(|(id, name, kind)| json!({ "id": id, "name": name, "type": kind })).collect();
    json!({ "id": TEAM_ID, "key": "GAR", "name": "Garden Club", "states": { "nodes": states } })
}

fn project() -> Value {
    json!({ "id": PROJECT_ID, "name": "Spring Planting", "description": "Get the beds ready, order supplies and plant by the end of April.", "status": { "name": "Started", "type": "started" }, "url": "https://linear.app/garden-club/project/spring-planting-a5b6c7d8", "targetDate": days::ymd(45), "lead": viewer(), "progress": 0.33, "updatedAt": days::iso_ago(7200) })
}

/// An issue as written down: number, title, description, state, assignee,
/// priority, days since it changed, whether it is in the project.
type Row = (u64, &'static str, &'static str, &'static str, Option<Value>, u8, i64, bool);

impl Linear {
    pub fn new() -> Linear {
        // number, title, description, state, assignee (None: nobody), priority, days since updated, in the project
        let rows: [Row; 6] = [
            (1, "Order compost for spring", "We need about 6 cubic yards for beds A to D. Get two quotes from local suppliers and order by the end of the week.", "In Progress", Some(viewer()), 2, 0, true),
            (2, "Fix the gate latch", "The latch on the north gate sticks in the cold. Replace it with the stainless one from the shed, or buy a new one.", "Todo", Some(viewer()), 3, 1, false),
            (3, "Plan the seed swap", "Pick a date, book the community room at the library, and ask everyone what they will bring.", "Todo", Some(viewer()), 3, 1, true),
            (4, "Build two raised beds", "Cedar boards are in the shed. Beds should be 4 by 8 feet, next to bed C.", "Todo", Some(other("Marco Reyes", "marco@example.com", 2)), 3, 3, true),
            (5, "Test the soil in bed A", "Use the club's pH kit and note the results in the planting plan.", "Done", Some(other("Priya Nair", "priya@example.com", 3)), 4, 6, true),
            (6, "Print signs for the herb corner", "Labels for basil, mint, thyme and sage. Laminate them.", "Todo", None, 4, 4, false),
        ];
        let issues = rows
            .into_iter()
            .map(|(n, title, description, state, assignee, priority, age_days, in_project)| {
                json!({
                    "id": format!("b2000000-0000-4000-8000-{n:012}"), "identifier": format!("GAR-{n}"), "number": n, "title": title, "description": description,
                    "url": format!("https://linear.app/garden-club/issue/GAR-{n}"), "priority": priority,
                    "priorityLabel": priority_label(priority as usize),
                    "createdAt": days::iso_ago((age_days + 7) * 86_400), "updatedAt": days::iso_ago(age_days * 86_400 + 1800),
                    "dueDate": null, "state": state_value(state), "assignee": assignee, "creator": viewer(),
                    "team": { "id": TEAM_ID, "key": "GAR", "name": "Garden Club" },
                    "project": if in_project { json!({ "id": PROJECT_ID, "name": "Spring Planting" }) } else { Value::Null },
                    "labels": { "nodes": [] },
                })
            })
            .collect();
        let comment = |n: u64, issue: u64, who: Value, body: &str, ago_s: i64| json!({ "id": format!("c3000000-0000-4000-8000-{n:012}"), "issueNumber": issue, "body": body, "createdAt": days::iso_ago(ago_s), "url": format!("https://linear.app/garden-club/issue/GAR-{issue}#comment-{n}"), "user": who });
        let comments = vec![
            comment(1, 1, other("Priya Nair", "priya@example.com", 3), "Green Valley quoted $38 a yard delivered. I will ask the other yard too.", 5 * 3600),
            comment(2, 1, viewer(), "Thanks. Let's go with whichever delivers before the 15th.", 2 * 3600),
            comment(3, 3, other("Sam Okafor", "sam@example.com", 4), "Saturday the 20th works for me. The community room is free after 2pm.", 20 * 3600),
        ];
        Linear { state: Arc::new(Mutex::new(State { issues, comments, next_number: 7, next_comment: 4 })) }
    }

    pub fn issue_count(&self) -> usize {
        self.state.lock().expect("linear lock").issues.len()
    }

    pub fn handler(&self) -> Handler {
        let state = Arc::clone(&self.state);
        Arc::new(move |req: &Request| {
            let signed_in = req.header("authorization").is_some_and(|a| a.starts_with("Bearer ") && a.len() > 7);
            if !signed_in {
                return Response::json(401, &json!({ "errors": [{ "message": "Authentication required, not authenticated", "extensions": { "type": "authentication error", "code": "AUTHENTICATION_ERROR", "userPresentableMessage": "You need to authenticate to access this operation." } }] }));
            }
            if req.method != "POST" || req.path != "/graphql" {
                return Response::json(404, &json!({ "errors": [{ "message": "Not found" }] }));
            }
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
            let Some(query) = body["query"].as_str() else {
                return Response::json(400, &json!({ "errors": [{ "message": "Must provide query string.", "extensions": { "code": "INVALID_INPUT" } }] }));
            };
            let vars = if body["variables"].is_object() { body["variables"].clone() } else { json!({}) };
            let mut st = state.lock().expect("linear lock");
            answer(&mut st, query, &vars)
        })
    }
}

impl Default for Linear {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether the document names the field `name` as a field: a word, then
/// `(` (with arguments) when `call`, else `{`, whitespace or a closing brace.
fn names(query: &str, name: &str, call: bool) -> bool {
    query.match_indices(name).any(|(at, _)| {
        let before = query[..at].chars().next_back();
        let after = query[at + name.len()..].trim_start();
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        !before.is_some_and(word) && !query[at + name.len()..].starts_with(word) && if call { after.starts_with('(') } else { !after.starts_with('(') }
    })
}

/// A variable's value for a `$name` in the document, or the argument itself.
fn arg(vars: &Value, key: &str) -> Value {
    vars[key].clone()
}

fn with_comments(issue: &Value, st: &State) -> Value {
    let mut i = issue.clone();
    let nodes: Vec<Value> = st.comments.iter().filter(|c| c["issueNumber"] == issue["number"]).map(|c| {
        let mut c = c.clone();
        c.as_object_mut().map(|o| o.remove("issueNumber"));
        c
    }).collect();
    i["comments"] = json!({ "nodes": nodes });
    i["team"] = team();
    i
}

fn find<'a>(st: &'a State, id: &str) -> Option<&'a Value> {
    st.issues.iter().find(|i| i["id"] == id || i["identifier"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(id)))
}

fn matches_filter(issue: &Value, filter: &Value) -> bool {
    let eq_ci = |v: &Value, want: &Value| v.as_str().zip(want.as_str()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    if filter["assignee"]["isMe"]["eq"] == json!(true) && issue["assignee"]["id"] != VIEWER_ID {
        return false;
    }
    if filter["assignee"]["isMe"]["eq"] == json!(false) && issue["assignee"]["id"] == VIEWER_ID {
        return false;
    }
    let team_key = &filter["team"]["key"];
    if !team_key.is_null() && !eq_ci(&issue["team"]["key"], &team_key["eqIgnoreCase"]) && issue["team"]["key"] != team_key["eq"] {
        return false;
    }
    let state_name = &filter["state"]["name"];
    if !state_name.is_null() && !eq_ci(&issue["state"]["name"], &state_name["eqIgnoreCase"]) && issue["state"]["name"] != state_name["eq"] {
        return false;
    }
    if let Some(t) = filter["state"]["type"]["eq"].as_str() {
        if issue["state"]["type"] != t {
            return false;
        }
    }
    true
}

fn refusal(message: &str, code: &str) -> Response {
    Response::json(200, &json!({ "errors": [{ "message": message, "extensions": { "type": "invalid input", "code": code, "userPresentableMessage": message } }] }))
}

fn answer(st: &mut State, query: &str, vars: &Value) -> Response {
    let mut data = serde_json::Map::new();
    if names(query, "viewer", false) {
        data.insert("viewer".into(), viewer());
    }
    if names(query, "organization", false) {
        data.insert("organization".into(), json!({ "id": "9f000000-0000-4000-8000-000000000001", "name": "Garden Club", "urlKey": "garden-club" }));
    }
    if names(query, "teams", true) {
        let key = vars["key"].as_str();
        let nodes = if key.is_none_or(|k| k.eq_ignore_ascii_case("GAR")) { vec![team()] } else { vec![] };
        data.insert("teams".into(), json!({ "nodes": nodes }));
    }
    if names(query, "issues", true) {
        let filter = arg(vars, "filter");
        let nodes: Vec<Value> = st.issues.iter().filter(|i| matches_filter(i, &filter)).rev().map(|i| with_comments(i, st)).collect();
        data.insert("issues".into(), json!({ "nodes": nodes }));
    }
    if names(query, "searchIssues", true) {
        let term = vars["term"].as_str().unwrap_or("").to_lowercase();
        let nodes: Vec<Value> = st.issues.iter().filter(|i| ["title", "description"].iter().any(|f| i[f].as_str().unwrap_or("").to_lowercase().contains(&term))).map(|i| with_comments(i, st)).collect();
        data.insert("searchIssues".into(), json!({ "nodes": nodes }));
    }
    if names(query, "issue", true) {
        let id = vars["id"].as_str().unwrap_or("");
        match find(st, id) {
            Some(i) => {
                data.insert("issue".into(), with_comments(i, st));
            }
            None => return refusal("Entity not found: Issue", "INVALID_INPUT"),
        }
    }
    if names(query, "projects", true) {
        data.insert("projects".into(), json!({ "nodes": [project()] }));
    }
    if names(query, "issueCreate", true) {
        let input = &vars["input"];
        let Some(title) = input["title"].as_str().filter(|t| !t.is_empty()) else { return refusal("title is required", "INVALID_INPUT") };
        let n = st.next_number;
        st.next_number += 1;
        let assignee = (input["assigneeId"] == VIEWER_ID).then(viewer);
        let priority = input["priority"].as_u64().unwrap_or(0).min(4) as usize;
        let issue = json!({
            "id": format!("b2000000-0000-4000-8000-{n:012}"), "identifier": format!("GAR-{n}"), "number": n, "title": title, "description": input["description"],
            "url": format!("https://linear.app/garden-club/issue/GAR-{n}"), "priority": priority, "priorityLabel": priority_label(priority),
            "createdAt": days::iso_ago(0), "updatedAt": days::iso_ago(0), "dueDate": input["dueDate"].as_str(), "state": state_value("Todo"), "assignee": assignee, "creator": viewer(),
            "team": { "id": TEAM_ID, "key": "GAR", "name": "Garden Club" }, "project": null, "labels": { "nodes": [] },
        });
        data.insert("issueCreate".into(), json!({ "success": true, "issue": issue }));
        st.issues.push(issue);
    }
    if names(query, "issueUpdate", true) {
        let input = vars["input"].clone();
        let id = vars["id"].as_str().unwrap_or("").to_string();
        let Some(issue) = st.issues.iter_mut().find(|i| i["id"] == id.as_str() || i["identifier"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&id))) else { return refusal("Entity not found: Issue", "INVALID_INPUT") };
        for field in ["title", "description", "priority", "dueDate"] {
            if !input[field].is_null() {
                issue[field] = input[field].clone();
            }
        }
        if let Some(sid) = input["stateId"].as_str() {
            if let Some((_, name, _)) = STATES.iter().find(|(i, _, _)| *i == sid) {
                issue["state"] = state_value(name);
            }
        }
        if let Some(a) = input["assigneeId"].as_str() {
            issue["assignee"] = if a == VIEWER_ID { viewer() } else { Value::Null };
        }
        issue["updatedAt"] = json!(days::iso_ago(0));
        data.insert("issueUpdate".into(), json!({ "success": true, "issue": issue.clone() }));
    }
    if names(query, "commentCreate", true) {
        let input = &vars["input"];
        let (Some(issue_id), Some(text)) = (input["issueId"].as_str(), input["body"].as_str()) else { return refusal("issueId and body are required", "INVALID_INPUT") };
        let Some(number) = find(st, issue_id).and_then(|i| i["number"].as_u64()) else { return refusal("Entity not found: Issue", "INVALID_INPUT") };
        let n = st.next_comment;
        st.next_comment += 1;
        let comment = json!({ "id": format!("c3000000-0000-4000-8000-{n:012}"), "issueNumber": number, "body": text, "createdAt": days::iso_ago(0), "url": format!("https://linear.app/garden-club/issue/GAR-{number}#comment-{n}"), "user": viewer() });
        data.insert("commentCreate".into(), json!({ "success": true, "comment": comment }));
        st.comments.push(comment);
    }
    if data.is_empty() {
        return refusal("Cannot query this field: the guide's Linear answers viewer, teams, issues, issue, searchIssues, projects, issueCreate, issueUpdate and commentCreate", "INVALID_INPUT");
    }
    Response::json(200, &json!({ "data": data }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gql(h: &Handler, query: &str, variables: Value) -> Value {
        let body = json!({ "query": query, "variables": variables }).to_string();
        let r = h(&Request::new("POST", "/graphql", &[("authorization", "Bearer mock_access_1")], body.as_bytes()));
        assert_eq!(r.status, 200);
        serde_json::from_slice(&r.body).expect("json")
    }

    /// The skill's "mine, in a team, in a state" read.
    #[test]
    fn issues_are_filtered_by_assignee_team_and_state() {
        let h = Linear::new().handler();
        let q = "query($filter: IssueFilter) { issues(filter: $filter, first: 25, orderBy: updatedAt) { nodes { identifier title state { name } } } }";
        let mine = gql(&h, q, json!({ "filter": { "assignee": { "isMe": { "eq": true } } } }));
        assert_eq!(mine["data"]["issues"]["nodes"].as_array().map(Vec::len), Some(3), "{mine}");
        let started = gql(&h, q, json!({ "filter": { "team": { "key": { "eqIgnoreCase": "gar" } }, "state": { "name": { "eqIgnoreCase": "In Progress" } } } }));
        assert_eq!(started["data"]["issues"]["nodes"][0]["title"], "Order compost for spring");
        let all = gql(&h, q, json!({}));
        assert_eq!(all["data"]["issues"]["nodes"].as_array().map(Vec::len), Some(6));
    }

    #[test]
    fn viewer_teams_projects_and_one_issue_with_comments() {
        let h = Linear::new().handler();
        let me = gql(&h, "query { viewer { name email } organization { name urlKey } }", json!({}));
        assert_eq!((&me["data"]["viewer"]["email"], &me["data"]["organization"]["urlKey"]), (&json!("robin@example.com"), &json!("garden-club")));
        assert_eq!(gql(&h, "query { teams(first: 100) { nodes { id key name } } }", json!({}))["data"]["teams"]["nodes"][0]["name"], "Garden Club");
        assert_eq!(gql(&h, "query { projects(first: 25) { nodes { name } } }", json!({}))["data"]["projects"]["nodes"][0]["name"], "Spring Planting");
        let issue = gql(&h, "query($id: String!) { issue(id: $id) { identifier comments(first: 50) { nodes { body } } } }", json!({ "id": "GAR-1" }));
        assert_eq!(issue["data"]["issue"]["comments"]["nodes"].as_array().map(Vec::len), Some(2), "{issue}");
        let missing = gql(&h, "query($id: String!) { issue(id: $id) { identifier } }", json!({ "id": "GAR-99" }));
        assert_eq!(missing["errors"][0]["extensions"]["code"], "INVALID_INPUT");
    }

    #[test]
    fn an_issue_and_a_comment_are_created() {
        let l = Linear::new();
        let h = l.handler();
        let made = gql(&h, "mutation($input: IssueCreateInput!) { issueCreate(input: $input) { success issue { identifier url } } }", json!({ "input": { "teamId": TEAM_ID, "title": "Buy twine", "assigneeId": VIEWER_ID } }));
        assert_eq!((&made["data"]["issueCreate"]["success"], &made["data"]["issueCreate"]["issue"]["identifier"]), (&json!(true), &json!("GAR-7")));
        assert_eq!(l.issue_count(), 7);
        let said = gql(&h, "mutation($input: CommentCreateInput!) { commentCreate(input: $input) { success comment { id url } } }", json!({ "input": { "issueId": "b2000000-0000-4000-8000-000000000002", "body": "Replaced it." } }));
        assert_eq!(said["data"]["commentCreate"]["success"], true);
        let moved = gql(&h, "mutation($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success issue { identifier state { name } } } }", json!({ "id": "GAR-2", "input": { "stateId": STATES[2].0 } }));
        assert_eq!(moved["data"]["issueUpdate"]["issue"]["state"]["name"], "Done");
        let r = h(&Request::new("POST", "/graphql", &[], b"{}"));
        assert_eq!(r.status, 401);
    }
}
