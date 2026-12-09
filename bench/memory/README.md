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
- Pass `--ablate chats|commit2|meta` to run all cases against an ablated world and verify provenance.

### 4. Run the evaluation & save a version-stamped scorecard
```sh
cargo run --release -- run \
  --state work/state.json \
  --out results/baseline-$(git rev-parse --short HEAD).json
```
- Streams every finished case incrementally to `<out>.jsonl` with a provenance header (resume safely with `--resume`, which retries `infra_error` / `timeout` rows).
- Add `--judge-url <openai-compatible-url> --judge-model <model>` for rubric-based LLM-as-judge grading (recommended for `advising`, `staleness`, `conflict`, `authority`, `partial`, `abstention`; without `--judge-url`, those cases are marked `provisional` in the scorecard).
- Add `--trials N` on a single `--state` to measure repeated-turn variance on a shared seeded agent and chat history (use `--order-seed <u64>` to deterministically shuffle case order). For fully independent repeats with zero cross-trial chat/memory carryover, run a fresh `seed --state work/state-r{i}.json` per repeat (optionally with a different `--order-seed` per repeat).

### 5. Compare baseline vs. candidate (strict matched-case deltas)
```sh
cargo run --release -- compare \
  results/baseline-<sha1>.json \
  results/candidate-<sha2>.json
```
Reports **both** end-to-end pass rate (counting timeouts/errors as failures) and jointly-scored accuracy, and refuses apples-to-oranges comparisons (`world_hash`, `cases_hash`, `ablate`, `principal_mode`, `seed_mode`, grader config, partial runs, or `world_drifted`) unless `--force` is passed.
