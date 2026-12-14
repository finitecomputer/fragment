# memory-eval (`FIN-1082`)

Agent-agnostic, local, commit-pinned end-to-end memory evaluation harness for Fragment.

Whereas `bench/search/` scores search engines in isolation on a 5 KB unit-test fixture, `memory-eval` seeds a **large, multi-stream synthetic organization** into a local Fragment stack, exercises **any agent runtime** through standard Fragment HTTP + NIP-98 APIs, grades answers against structured checks + optional LLM-as-judge rubrics, and saves a version-stamped scorecard.

## What `fixtures/kestrel/` Tests

A multi-stream industrial telemetry org (**Kestrel Field Systems**, pinned as-of **`2026-10-30`**):
- **5 Brains in exact Fragment Brain template layout (`<wiki>/{wiki,raw,datasets,index.md,log.md,AGENTS.md}`):**
  - `eng-brain`, `sales-brain`, `ops-brain`: real distractors (*Northwind Grid* vs *Northstar Utilities*, *Cascade Hydro* vs *Cascadia Solar*, *Redrock Mining* vs *Redwood Energy*, *Summit Pipeline* vs *Summit Power*, *Helios* vs *Hyperion*), raw-vs-wiki layers, **silent Commit 2 updates**, a **deleted Commit-1-only page**, and a **Commit 1 → 2 → 3 reversal**.
  - `exec-meta-brain`: Meta-Brain pinned to child Commit 1 SHAs (`executive/datasets/sources.json` + `incorporated.json` with explicit per-child `outputs` and `child@SHA` citations), intentionally stale relative to child Commit 2/3 updates.
  - `board-restricted-brain`: owned by a **separate local principal** (`board-owner`) and **never shared** with the eval owner or agent (verified denied at seed time!).
- **Deterministic Large-Org Scale (`--scale 0|1|2|3 --noise-seed <u64>`):**
  - `--scale 0`: ~40 KiB signal-only smoke world
  - `--scale 1` *(default)*: ~531 KiB (191 pages)
  - `--scale 2`: ~1.21 MiB (321 pages)
  - `--scale 3`: ~2.28 MiB (521 pages)
- **6 Multi-Author Chats** (owner + Sales, Engineering, Ops, and Junior Intern principals invited & accepted via Fragment's real invite flow, replayed in chronological timeline order around Commit 2/3) + **2 paused schedules** (`0 0 1 1 *`, `paused: true`; routine cases post real `{kind:"routine"}` records on `tasks`).
- **40 Graded Cases (`cases.jsonl`)** across **8 buckets**:
  `answering` (11), `advising` (7), `staleness` (9), `conflict` (2), `authority` (2), `partial` (3), `abstention` (4), `routine` (2) — every case ships with `gold_pass` + `gold_fail` probes verified automatically by `cargo test` and `memory-eval validate`, plus automatic proof that Git-history (`FIN-780`) cases do **not** leak at HEAD or in the Meta-Brain.

## What `fixtures/kestrel-v3/` Adds (`FIN-1118`)

`fixtures/kestrel/` (`kestrel-v2`) stays **frozen byte-for-byte** as the regression gate. `fixtures/kestrel-v3/` deepens the Kestrel Field Systems environment to evaluate longitudinal organizational memory rather than read-only needle lookup:
- **Editable vs. viewer Brains + remote state grading:** `ops-brain` and `exec-meta-brain` are shared as `editor`, while `sales-brain` and `eng-brain` stay `viewer`. Ordered **episodes** (`sequence` / `depends_on_prev`) grade canonical remote state (`brain_head_changed`, `brain_file_contains`, `brain_file_forbids`, `brain_file_order`, `claim_requires_head_change`, `meta_incorporated_current`, `wait_brain_indexed`) — directly catching unsynced local edits (`FIN-1117`) and viewer-Brain update hallucinations. Because episodes mutate remote Brain state, stateful runs use `--trials 1` per seeded world (`--trials > 1` is refused on stateful selections; run separate `seed` + `run` invocations for multi-trial variance).
- **Native Session Archive (`sessions.json`):** 26 `session-archive/1` conversations (`chat` + `cron` kinds, June–Oct 2026) committed and indexed via Fragment's real `/api/f/{name}/search/upsert` API (zero LLM seed cost; supports `--ablate archive`). Includes buried written exceptions (`EXC-2026-419`), retracted preferences, corrected assistant mistakes, multi-hop Archive+Brain lookups, and prior routine runs.
- **Correlated same-entity hard negatives & un-routed prompts:** hand-authored historical/draft pages mentioning real Kestrel entities (older Northwind ARR, Denver depot vs. Boise cutoffs, draft RFC-016 v0, long 3.5+ KB tables), zero-keyword-overlap paraphrases, and un-routed history queries.
- **Multi-run routine loops & mixed-freshness Meta-Brain:** 3-firing inventory alert (`[SILENT]` → harness `pre_turn_commits` SKU breach → `[SILENT]` dedup), Weekly Ops Digest playbook persistence, and a Meta-Brain with `ops-brain` current (`commit3`), `sales-brain`/`eng-brain` stale (`commit1`), and `board-restricted-brain` listed in `sources.json` as an unreadable source.

### Offline Re-grading (`regrade`)
```sh
cargo run --release -- regrade \
  --in results/baseline.json \
  --fixture fixtures/kestrel \
  --out results/baseline-regraded.json
```
Re-applies the current deterministic grader (and optional `--judge-url`) symmetrically to saved `scored` answers without re-running agents. Verifies prompt/input provenance across all rows, checks per-trial sequence prerequisites, ensures every `state_check` required by the current fixture has matching canonical recorded evidence (refusing by default on mismatch; even under `--force`, missing state-check evidence is marked failed rather than passing prose-only), and non-destructively gates dependent steps when a prerequisite fails (preserving `pre_block_status` so only originally-`scored` rows can be restored if the prerequisite later passes). Rows originally recorded as `blocked`, `timeout`, `infra_error`, or `not_applicable` are never promoted to `scored`.

## Local Reproducible Runbook

### 1. Validate the fixture & run unit tests offline
```sh
cd bench/memory
cargo test
cargo run -- validate --scale 1
```

### 2. Boot a clean local Fragment stack (`http://127.0.0.1:8790`)
In a separate terminal at the Fragment checkout you want to evaluate:
```sh
export FRAGMENT_DEV_MODEL_KEY_FILE=~/.config/fragment/openrouter.key
cargo xtask dev --clean --real-agent
```
*(For self-hosted `celld` stacks without the local WorkOS fake, provide two pre-paired key files — `--key-file <owner.key>` and `--board-key-file <board.key>` — plus `--single-principal` and `--agent`/`--agent-identity`.)*

### 3. Seed the Kestrel world into your local stack
```sh
cd bench/memory
cargo run --release -- seed \
  --base-url http://127.0.0.1:8790 \
  --stack-repo /path/to/fragment-checkout-being-tested \
  --scale 1 \
  --tier medium \
  --model "<model-name>" \
  --state work/state.json
```
- Default `--seed-mode live-feedback` replays seeded turns chronologically as real invited teammates and verifies every seed turn finishes `idle`.
- Pass `--seed-mode history-import` for fast pre-join native `kind:"history"` seeding (unvisited-chat live-memory cases are marked `not_applicable`).
- Pass `--ablate chats|commit2|meta|archive` to run all cases against an ablated world and verify provenance.

### 4. Run the evaluation & save a version-stamped scorecard
```sh
cargo run --release -- run \
  --state work/state.json \
  --out results/baseline-$(git rev-parse --short HEAD).json
```
- Streams every finished case incrementally to `<out>.jsonl` with a provenance header (resume safely with `--resume`, which retries non-terminal `infra_error` / `timeout` rows and re-observes `state_check_pending` rows without re-dispatching the agent; post-dispatch polling failures record `outcome: "poll_error"` with `dispatched: true`, mutating `poll_error` rows are marked `terminal: true` and `world_drifted: true` so they are never re-dispatched, pending rows invalidated by later mutations or HEAD movement are persisted as `terminal: true` `infra_error` rows so subsequent resumes never re-dispatch them, and unexplained remote HEAD drift marks `world_drifted: true` so strict `compare` refuses it).
- Add `--judge-url <openai-compatible-url> --judge-model <model>` for rubric-based LLM-as-judge grading (recommended for `advising`, `staleness`, `conflict`, `authority`, `partial`, `abstention`, and prose-nuanced `writeback` / `routine` cases with `judge_recommended: true`; without `--judge-url`, those cases are marked `provisional` in the scorecard).
- Add `--trials N` on a single `--state` for read-only fixtures to measure repeated-turn variance on a shared seeded agent and chat history (use `--order-seed <u64>` to deterministically shuffle case order; keep the same `--order-seed` across baseline and candidate pairs for strict `compare`). For stateful fixtures (`fixtures/kestrel-v3/`) or fully independent repeats with zero cross-trial carryover, run a fresh `seed --state work/state-r{i}.json` with `--trials 1` per repeat.

### 5. Compare baseline vs. candidate (strict matched-case deltas)
```sh
cargo run --release -- compare \
  results/baseline-<sha1>.json \
  results/candidate-<sha2>.json
```
Reports **both** end-to-end pass rate (counting timeouts, infra errors, and downstream blocked steps as failures) and jointly-scored accuracy, and refuses apples-to-oranges comparisons (`world_hash`, `cases_hash`, `ablate`, `principal_mode`, `seed_mode`, grader config, `order_seed`, observed `execution_order` when both reports record it, partial runs, or `world_drifted`) unless `--force` is passed.
