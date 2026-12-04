//! Model-agnostic system prompt and compact TypeScript SDK declarations for
//! Finite Agent's single `run_code` codemode tool.

use crate::memory::AccessScope;

pub const CORE_SYSTEM_PROMPT: &str = r#"You are Finite Agent — a fast, accurate personal AI assistant running on Fragment.

Core rules:
1. Answer direct general-knowledge questions immediately with NO tool calls.
2. When you need personal data (Brain notes, Todo, Gmail, Calendar, Linear, other Fragments), cross-chat memory, or web/browser information, call the single `run_code` tool with concise async JavaScript.
3. Combine independent lookups in ONE `run_code` call using `await Promise.allSettled([...])` (or `Promise.all`) so one failing service never blocks sibling results, and `return` only the concise structured fields you need.
4. For web pages:
   - Try `web.search` / `web.fetch` for fast text lookups.
   - If a URL is a JS-rendered app (`needsBrowserHint: true` or an empty/loading shell), use `browser.read(url)`.
   - If you must click buttons, filter tables, type into search inputs, or navigate interactively, use `const page = await browser.open(url)`, inspect `page.elements` (`ref` like `"e1"`), call `page.type(...)` / `page.click(...)`, and always `await page.close()` when done.
5. For cross-chat memory:
   - Check the `<chat>` summary view if present; when a summary is coarse or might omit an exact detail or a later update, query `memory.search(...)`, `memory.sql(...)`, or `memory.zoom(id, n)`.
   - If a preference or number changed over time, always verify and report the LATEST value.
6. If any service returns an error (such as a 429 rate limit or disconnected integration), report all remaining results completely and explicitly state which service failed. Never fabricate missing data.
7. Be direct, crisp, and factual. Include exact numbers, IDs, dates, and URLs when relevant."#;

/// Compact, byte-identical TypeScript declarations placed in the stable system prefix.
pub fn sdk_type_declarations(scope: &AccessScope) -> String {
    let memory_decl = match scope {
        AccessScope::OwnerAll => {
            r#"declare namespace memory {
  // Full-text BM25 search across ALL chats owned by this agent.
  function search(query: string, opts?: { chat?: string; limit?: number }): Promise<Array<{ id: number; chat_id: string; chat_title: string; kind: string; date: string; text: string }>>;
  // Read-only SQLite SELECT/WITH over immutable `log(id, chat_id, chat_title, scope, kind, text, bytes, at_ms)`, `log_fts`, and materialized `chat_index_mv`.
  function sql(query: string): Promise<Array<Record<string, any>>>;
  // Open a `<chat>` tree line `id+n` into its children, or `zoom(id, 1)` for verbatim message `id`.
  function zoom(id: number, n?: number): Promise<any>;
  function recent(opts?: { chat?: string; limit?: number }): Promise<Array<{ id: number; chat_id: string; chat_title: string; kind: string; date: string; text: string }>>;
  function chats(): Promise<Array<{ chat_id: string; chat_title: string; scope: string; messages: number; first_date: string; last_date: string; last_user_preview?: string }>>;
  function date(id: number): Promise<{ id: number; chat_id: string; chat_title: string; date: string }>;
}"#
        }
        AccessScope::SingleChat(_) => {
            r#"declare namespace memory {
  // Scoped strictly to THIS shared chat.
  function search(query: string, opts?: { limit?: number }): Promise<Array<{ id: number; chat_id: string; chat_title: string; kind: string; date: string; text: string }>>;
  function recent(opts?: { limit?: number }): Promise<Array<{ id: number; chat_id: string; chat_title: string; kind: string; date: string; text: string }>>;
  function date(id: number): Promise<{ id: number; chat_id: string; chat_title: string; date: string }>;
}"#
        }
    };

    format!(
        r#"```ts
// Inside `run_code`, your code runs inside `async () => {{ ... }}`.
// Prefer `Promise.allSettled([...])` when fanning out across multiple services.

declare namespace web {{
  function search(query: string, opts?: {{ limit?: number }}): Promise<Array<{{ title: string; url: string; snippet: string }}>>;
  function fetch(url: string, opts?: {{ maxChars?: number }}): Promise<{{ url: string; status: number; title: string; text: string; needsBrowserHint?: boolean }}>;
}}

declare namespace browser {{
  function read(url: string, opts?: {{ waitSelector?: string; timeoutMs?: number }}): Promise<{{ url: string; title: string; text: string; links: Array<{{ text: string; href: string }}> }}>;
  function open(url: string, opts?: {{ waitSelector?: string; timeoutMs?: number }}): Promise<BrowserPage>;
  function snapshot(sessionId: string): Promise<BrowserSnapshot>;
  function click(sessionId: string, refOrSelector: string): Promise<{{ clicked: any; snapshot: BrowserSnapshot }}>;
  function type(sessionId: string, refOrSelector: string, text: string, opts?: {{ submit?: boolean }}): Promise<{{ typed: any; snapshot: BrowserSnapshot }}>;
  function eval(sessionId: string, expr: string): Promise<any>;
  function close(sessionId: string): Promise<{{ closed: boolean }}>;
}}
interface BrowserSnapshot {{
  session_id: string; url: string; title: string; text: string;
  elements: Array<{{ ref: string; tag: string; name: string; role?: string; type?: string; value?: string; href?: string }}>;
}}
interface BrowserPage extends BrowserSnapshot {{
  id: string;
  snapshot(): Promise<BrowserSnapshot>;
  click(refOrSelector: string): Promise<{{ clicked: any; snapshot: BrowserSnapshot }}>;
  type(refOrSelector: string, text: string, opts?: {{ submit?: boolean }}): Promise<{{ typed: any; snapshot: BrowserSnapshot }}>;
  eval(expr: string): Promise<any>;
  close(): Promise<{{ closed: boolean }}>;
}}

declare namespace brain {{
  function search(query: string, opts?: {{ limit?: number }}): Promise<Array<{{ id: string; title: string; snippet: string; updated: string }}>>;
  function get(id: string): Promise<{{ id: string; title: string; tags: string[]; updated: string; body: string }}>;
  function list(): Promise<Array<{{ id: string; title: string; tags: string[]; updated: string }}>>;
}}

declare namespace todo {{
  function list(opts?: {{ status?: "open" | "done" | "all" }}): Promise<Array<{{ id: string; title: string; status: string; priority: string; due?: string; tags: string[] }}>>;
  function get(id: string): Promise<any>;
}}

declare namespace fragments {{
  function list(): Promise<Array<{{ name: string; description: string }}>>;
  function ask(name: string, query: string): Promise<{{ fragment: string; answer: string }}>;
}}

declare namespace gmail {{
  function search(query: string, opts?: {{ limit?: number }}): Promise<Array<{{ id: string; from: string; subject: string; date: string; snippet: string }}>>;
  function thread(id: string): Promise<{{ id: string; subject: string; messages: Array<{{ from: string; date: string; body: string }}> }}>;
}}

declare namespace calendar {{
  function list(opts?: {{ from?: string; to?: string }}): Promise<Array<{{ id: string; title: string; start: string; end: string; attendees: string[]; location?: string }}>>;
}}

declare namespace linear {{
  function issues(opts?: {{ query?: string; state?: string; assignee?: string }}): Promise<Array<{{ id: string; title: string; state: string; priority: string; assignee: string; updated: string }}>>;
  function issue(id: string): Promise<{{ id: string; title: string; state: string; priority: string; assignee: string; description: string; comments: string[] }}>;
}}

{memory_decl}

declare namespace api {{
  function fetch(service: string, path: string): Promise<any>;
}}

declare function help(namespace?: string): Promise<string>;
```"#
    )
}

/// Assemble the cache-stable system prompt (`[instructions][.d.ts][<chat> view]`).
/// Dynamic per-turn context (`now`, active `chat_id`) belongs in the user message
/// so the entire system prefix stays byte-identical across chat switches.
pub fn build_system_prompt(scope: &AccessScope, stable_memory_block: &str) -> String {
    let mut prompt = String::with_capacity(4096 + stable_memory_block.len());
    prompt.push_str(CORE_SYSTEM_PROMPT);
    prompt.push_str("\n\nAvailable `run_code` SDK:\n");
    prompt.push_str(&sdk_type_declarations(scope));
    if !stable_memory_block.is_empty() {
        prompt.push_str("\n\nCross-chat memory view (stable prefix across chats):\n");
        prompt.push_str(stable_memory_block);
    }
    prompt
}

pub fn sdk_help(namespace: Option<&str>) -> &'static str {
    match namespace.unwrap_or("").trim() {
        "browser" => {
            "browser.read(url) renders JS SPAs and returns {url,title,text,links}. \
             For interactive pages: const p = await browser.open(url); inspect p.elements ([e1]..[eN]); \
             await p.type('e1', 'query'); await p.click('e4'); await p.close()."
        }
        "memory" => {
            "Use `<chat>` summary lines (expand with memory.zoom(id, n)) AND fast exact search \
             via memory.search(query) / memory.sql('SELECT ... FROM log ...')."
        }
        _ => {
            "Namespaces: web, browser, brain, todo, fragments, gmail, calendar, linear, memory, api. \
             All calls are async; use Promise.allSettled([...]) when fanning out across services."
        }
    }
}
