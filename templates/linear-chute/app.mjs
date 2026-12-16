// Linear Board Chute (FIN-1122): members-only chute that captures issues and/or
// documents from one selected Linear team or project into a Brain's
// `<wiki>/raw/linear/` archive via FIN-1121 `job.invoke(brain, "ingest")`.
//
// Security & retention posture:
// - Strictly read-only GraphQL queries against https://api.linear.app/graphql
//   using a Vault-lent Linear connected account (`LINEAR_TOKEN`, FIN-1101).
// - SQLite stores only configuration, revisioned sync cursors, workspace picker
//   labels, and sync telemetry — never raw issue descriptions, comments, or docs.
import { DurableObject } from "cloudflare:workers";
import {
  LINEAR_PLACEHOLDER,
  MAX_FETCH_BYTES_PER_RUN,
  MAX_PAGES_PER_RUN,
  PAGE_SIZE,
  QUERIES,
  TARGETS_LIMIT,
  buildDocumentsVariables,
  buildIssuesVariables,
  buildLinearRequest,
  classifyLinearError,
  computeNextStreamState,
  emptyStreamState,
  extractConnectionPage,
  isBatchConfirmed,
  isExpiredCursorError,
  normalizeDocument,
  normalizeIssue,
  partitionIngestBatches,
  summarizeError,
  validateConfig,
} from "./applib/linear.mjs";

const SYNC_STALE_MS = 5 * 60 * 1000;
const utf8 = new TextEncoder();

async function linearQuery(job, query, variables) {
  const { url, init } = buildLinearRequest(query, variables);
  const resp = await job.fetch(url, init);
  const rawText = resp.text();
  const bytes = utf8.encode(rawText).length;
  let parsed = null;
  try {
    parsed = rawText ? JSON.parse(rawText) : null;
  } catch {
    parsed = null;
  }
  const graphqlErrors = Array.isArray(parsed?.errors) ? parsed.errors : [];
  if (!resp.ok || graphqlErrors.length > 0) {
    const err = new Error(classifyLinearError(resp.status, parsed));
    err.status = resp.status;
    err.graphqlErrors = graphqlErrors;
    throw err;
  }
  if (!parsed || typeof parsed !== "object" || !parsed.data || typeof parsed.data !== "object") {
    throw new Error("Linear GraphQL returned an empty response without data");
  }
  return { data: parsed.data, bytes };
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
  }

  #get(key, fallback = null) {
    const row = this.ctx.storage.sql.exec("SELECT v FROM kv WHERE k = ?", key).toArray()[0];
    if (!row) return fallback;
    try {
      return JSON.parse(row.v);
    } catch {
      return fallback;
    }
  }

  #set(key, value) {
    if (value === null || value === undefined) {
      this.ctx.storage.sql.exec("DELETE FROM kv WHERE k = ?", key);
    } else {
      this.ctx.storage.sql.exec(
        "INSERT INTO kv (k, v) VALUES (?, ?) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        key,
        JSON.stringify(value),
      );
    }
  }

  #revision() {
    return Number(this.#get("revision", 0) || 0);
  }

  #bumpRevision() {
    const next = this.#revision() + 1;
    this.#set("revision", next);
    return next;
  }

  #streams() {
    const saved = this.#get("streams") || {};
    return {
      issues: { ...emptyStreamState(), ...(saved.issues || {}) },
      docs: { ...emptyStreamState(), ...(saved.docs || {}) },
    };
  }

  #telemetry() {
    const saved = this.#get("telemetry") || {};
    const now = Date.now();
    const syncing = Boolean(saved.syncing && saved.syncStartedAt && now - saved.syncStartedAt < SYNC_STALE_MS);
    return {
      syncing,
      syncRunId: syncing ? (saved.syncRunId ?? null) : null,
      syncStartedAt: saved.syncStartedAt ?? null,
      lastSyncAt: saved.lastSyncAt ?? null,
      lastSuccessAt: saved.lastSuccessAt ?? null,
      lastCommit: saved.lastCommit ?? null,
      totalCreated: Number(saved.totalCreated ?? 0),
      totalDuplicates: Number(saved.totalDuplicates ?? 0),
      syncCount: Number(saved.syncCount ?? 0),
      hasMore: Boolean(saved.hasMore),
      lastError: saved.lastError ?? null,
      discoverError: saved.discoverError ?? null,
      nextStream: Number(saved.nextStream ?? 0) % 2,
    };
  }

  #leaseMatches(revision, runId) {
    const curRev = this.#revision();
    if (curRev !== revision) return false;
    const saved = this.#get("telemetry") || {};
    if (!saved.syncing || saved.syncRunId !== runId) return false;
    return true;
  }

  status() {
    const t = this.#telemetry();
    return {
      readOnly: true,
      provider: "linear",
      placeholder: LINEAR_PLACEHOLDER,
      revision: this.#revision(),
      config: this.#get("config"),
      streams: this.#streams(),
      targets: this.#get("targets"),
      telemetry: {
        syncing: t.syncing,
        syncStartedAt: t.syncStartedAt,
        lastSyncAt: t.lastSyncAt,
        lastSuccessAt: t.lastSuccessAt,
        lastCommit: t.lastCommit,
        totalCreated: t.totalCreated,
        totalDuplicates: t.totalDuplicates,
        syncCount: t.syncCount,
        hasMore: t.hasMore,
        lastError: t.lastError,
        discoverError: t.discoverError,
      },
    };
  }

  configure(input, call) {
    const next = validateConfig(input);
    const prev = this.#get("config");
    const targetChanged =
      !prev ||
      prev.scopeType !== next.scopeType ||
      prev.scopeId !== next.scopeId ||
      prev.brain !== next.brain ||
      prev.wiki !== next.wiki;
    this.#set("config", next);
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    if (targetChanged || input.resetCursor === true) {
      this.#set("streams", { issues: emptyStreamState(), docs: emptyStreamState() });
      this.#set("telemetry", { ...t, syncing: false, syncRunId: null, syncStartedAt: null, hasMore: false, lastError: null, nextStream: 0 });
    } else {
      // Clear any stale lease so an in-flight sync on the prior revision cannot overwrite state.
      this.#set("telemetry", { ...t, syncing: false, syncRunId: null, syncStartedAt: null, lastError: null });
    }
    call.publish("state", { event: "configured", revision: rev, scopeType: next.scopeType, scopeId: next.scopeId, brain: next.brain, wiki: next.wiki, enabled: next.enabled }, "state");
    return this.status();
  }

  clear_config(_input, call) {
    this.#set("config", null);
    this.#set("streams", { issues: emptyStreamState(), docs: emptyStreamState() });
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, syncing: false, syncRunId: null, syncStartedAt: null, hasMore: false, lastError: null, nextStream: 0 });
    call.publish("state", { event: "cleared", revision: rev }, "state");
    return this.status();
  }

  reset_cursors(_input, call) {
    this.#set("streams", { issues: emptyStreamState(), docs: emptyStreamState() });
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, syncing: false, syncRunId: null, syncStartedAt: null, hasMore: false, lastError: null, nextStream: 0 });
    call.publish("state", { event: "cursors_reset", revision: rev }, "state");
    return this.status();
  }

  save_targets(input, call) {
    const targets = {
      viewer: input.viewer ?? null,
      organization: input.organization ?? null,
      teams: Array.isArray(input.teams) ? input.teams.slice(0, TARGETS_LIMIT) : [],
      projects: Array.isArray(input.projects) ? input.projects.slice(0, TARGETS_LIMIT) : [],
      fetchedAt: Date.now(),
    };
    this.#set("targets", targets);
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, discoverError: null });
    call.publish("state", { event: "discovered", teams: targets.teams.length, projects: targets.projects.length }, "state");
    return targets;
  }

  record_discover_error({ error }, call) {
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, discoverError: String(error || "").slice(0, 280) });
    call.publish("state", { event: "discover_error" }, "state");
    return { ok: true };
  }

  // Atomically checks configuration, acquires an exclusive sync lease for
  // `runId`, and snapshots `(revision, config, streams, nextStream)` so an
  // overlapping or reconfigured run can never corrupt cursors.
  begin_sync({ runId, force = false }, call) {
    const config = this.#get("config");
    if (!config) {
      return { acquired: false, reason: "not_configured" };
    }
    if (!config.enabled && force !== true) {
      return { acquired: false, reason: "paused" };
    }
    const now = Date.now();
    const t = this.#telemetry();
    if (t.syncing && t.syncRunId !== null && t.syncRunId !== runId) {
      return { acquired: false, reason: "already_running" };
    }
    const revision = this.#revision();
    this.#set("telemetry", {
      ...t,
      syncing: true,
      syncRunId: runId,
      syncStartedAt: now,
      lastSyncAt: now,
      lastError: null,
    });
    call.publish("state", { event: "sync_started", at: now }, "state");
    return {
      acquired: true,
      revision,
      config,
      streams: this.#streams(),
      nextStream: t.nextStream,
    };
  }

  check_lease({ revision, runId }) {
    return { ok: this.#leaseMatches(revision, runId) };
  }

  checkpoint_stream({ revision, runId, stream, state, created = 0, duplicates = 0, commit = null }, call) {
    if (stream !== "issues" && stream !== "docs") {
      throw new Error(`unknown stream: ${stream}`);
    }
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const streams = this.#streams();
    streams[stream] = {
      since: state.since ?? null,
      cursor: state.cursor ?? null,
      sweepSince: state.sweepSince ?? null,
      sweepHighWater: state.sweepHighWater ?? null,
    };
    this.#set("streams", streams);
    const t = this.#telemetry();
    const nextTelemetry = {
      ...t,
      syncing: true,
      syncRunId: runId,
      syncStartedAt: Date.now(),
      totalCreated: t.totalCreated + Number(created || 0),
      totalDuplicates: t.totalDuplicates + Number(duplicates || 0),
      lastCommit: commit || t.lastCommit,
      hasMore: Boolean(streams.issues.cursor || streams.docs.cursor),
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "checkpoint", stream, created, duplicates, hasMore: nextTelemetry.hasMore }, "state");
    return { stale: false, streams, telemetry: nextTelemetry };
  }

  reset_stream_cursor({ revision, runId, stream }, call) {
    if (stream !== "issues" && stream !== "docs") {
      throw new Error(`unknown stream: ${stream}`);
    }
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const streams = this.#streams();
    streams[stream] = {
      since: streams[stream].since,
      cursor: null,
      sweepSince: null,
      sweepHighWater: null,
    };
    this.#set("streams", streams);
    call.publish("state", { event: "cursor_expired_reset", stream }, "state");
    return { stale: false, state: streams[stream] };
  }

  finish_sync({ revision, runId, hasMore = false, commit = null, nextStream = 0 }, call) {
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const now = Date.now();
    const t = this.#telemetry();
    const nextTelemetry = {
      ...t,
      syncing: false,
      syncRunId: null,
      syncStartedAt: null,
      lastSyncAt: now,
      lastSuccessAt: now,
      lastCommit: commit || t.lastCommit,
      syncCount: t.syncCount + 1,
      hasMore: Boolean(hasMore),
      lastError: null,
      nextStream: Number(nextStream || 0) % 2,
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "sync_finished", hasMore: nextTelemetry.hasMore, commit: nextTelemetry.lastCommit }, "state");
    return { stale: false, telemetry: nextTelemetry };
  }

  record_error({ revision, runId, error }, call) {
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const now = Date.now();
    const t = this.#telemetry();
    const nextTelemetry = {
      ...t,
      syncing: false,
      syncRunId: null,
      syncStartedAt: null,
      lastSyncAt: now,
      lastError: String(error || "Sync failed").slice(0, 280),
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "sync_error" }, "state");
    return { stale: false, telemetry: nextTelemetry };
  }

  // Read-only discovery job: lists Linear teams and projects from the owner's
  // Vault-lent Linear connection so the UI dropdown can select one.
  async discover(_input, job) {
    try {
      const { data } = await linearQuery(job, QUERIES.LIST_TARGETS, { first: TARGETS_LIMIT });
      const viewer = data.viewer ? { id: data.viewer.id, name: data.viewer.name, email: data.viewer.email ?? null } : null;
      const organization = data.organization
        ? { id: data.organization.id, name: data.organization.name, urlKey: data.organization.urlKey ?? null }
        : null;
      const teams = (data.teams?.nodes || []).map((t) => ({ id: t.id, key: t.key, name: t.name }));
      const projects = (data.projects?.nodes || []).map((p) => ({
        id: p.id,
        name: p.name,
        slugId: p.slugId ?? null,
        state: p.state ?? null,
        teams: (p.teams?.nodes || []).map((t) => ({ id: t.id, key: t.key, name: t.name })),
      }));
      await job.call("save_targets", { viewer, organization, teams, projects });
      return { readOnly: true, viewer, organization, teams, projects };
    } catch (err) {
      const msg = summarizeError(err);
      await job.call("record_discover_error", { error: msg });
      throw new Error(msg);
    }
  }

  // Cron + manual sync job: acquires exclusive lease + config revision,
  // fairly round-robins enabled streams (`issues` and `docs`), partitions pages
  // inside both 16-item and 220 KiB input bounds, delivers via `job.invoke`, and
  // checkpoints cursors ONLY after every sub-batch is confirmed and lease holds.
  async sync(input, job) {
    const runId = Number.isSafeInteger(job.run) ? job.run : 0;
    const lease = await job.call("begin_sync", { runId, force: input?.force === true });
    if (!lease.acquired) {
      return { skipped: true, reason: lease.reason };
    }

    const { revision, config, streams } = lease;
    const origin = job.fragment || "linear-chute";
    let pages = 0;
    let fetched = 0;
    let totalCreated = 0;
    let totalDuplicates = 0;
    let lastCommit = null;
    let fetchBytes = 0;

    // Fair round-robin queue of enabled streams; rotate starting stream across ticks.
    const enabledStreams = [];
    if (config.includeIssues) enabledStreams.push("issues");
    if (config.includeDocs) enabledStreams.push("docs");
    const startOffset = enabledStreams.length > 1 ? (lease.nextStream % enabledStreams.length) : 0;
    const queue = enabledStreams.slice(startOffset).concat(enabledStreams.slice(0, startOffset));
    const nextStream = (lease.nextStream + 1) % 2;

    try {
      while (queue.length > 0 && pages < MAX_PAGES_PER_RUN && fetchBytes < MAX_FETCH_BYTES_PER_RUN) {
        const streamName = queue.shift();
        let cur = streams[streamName] || emptyStreamState();

        const query = streamName === "issues" ? QUERIES.LIST_ISSUES : QUERIES.LIST_DOCUMENTS;
        const activeSince = cur.cursor !== null ? cur.sweepSince : cur.since;
        const vars = streamName === "issues"
          ? buildIssuesVariables({ scopeType: config.scopeType, scopeId: config.scopeId, since: activeSince, after: cur.cursor, first: PAGE_SIZE })
          : buildDocumentsVariables({ scopeType: config.scopeType, scopeId: config.scopeId, since: activeSince, after: cur.cursor, first: PAGE_SIZE });

        let pageResult;
        try {
          pageResult = await linearQuery(job, query, vars);
        } catch (err) {
          // Safe fallback if a Relay pagination cursor expired across cron ticks:
          // clear ONLY the active pagination cursor (keeping `since` untouched)
          // and retry this stream from page 1.
          if (cur.cursor !== null && isExpiredCursorError(err.message, err.graphqlErrors)) {
            const reset = await job.call("reset_stream_cursor", { revision, runId, stream: streamName });
            if (reset.stale) {
              return { aborted: true, reason: "config_changed", pages, fetched, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit };
            }
            streams[streamName] = reset.state;
            queue.unshift(streamName);
            continue;
          }
          throw err;
        }

        pages++;
        fetchBytes += pageResult.bytes;
        const fieldName = streamName === "issues" ? "issues" : "documents";
        const { nodes, pageInfo } = extractConnectionPage(pageResult.data, fieldName);
        fetched += nodes.length;

        const items = nodes.map((node) =>
          streamName === "issues"
            ? normalizeIssue(node, { wiki: config.wiki, origin })
            : normalizeDocument(node, { wiki: config.wiki, origin }),
        );

        let pageCreated = 0;
        let pageDuplicates = 0;
        let pageCommit = null;

        if (items.length > 0) {
          const batches = partitionIngestBatches(items);
          for (const batch of batches) {
            const lease = await job.call("check_lease", { revision, runId });
            if (!lease?.ok) {
              return { aborted: true, reason: "config_changed", pages, fetched, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit };
            }
            const res = await job.invoke(config.brain, "ingest", { items: batch }, { wait: true });
            if (!isBatchConfirmed(res, batch.length)) {
              const rejected = Array.isArray(res?.items) ? res.items.filter((i) => i?.status === "rejected") : [];
              const detail = rejected.length > 0
                ? rejected.map((r) => `${r.externalId}: ${r.reason}`).join("; ")
                : "brain ingest did not return a confirmed commit for all items";
              throw new Error(`Brain ingest refused batch (cursor not advanced): ${detail}`);
            }
            pageCreated += Number(res.created ?? 0);
            pageDuplicates += Number(res.skipped_duplicate ?? 0);
            if (typeof res.commit === "string" && res.commit.trim()) {
              pageCommit = res.commit;
            }
          }
          totalCreated += pageCreated;
          totalDuplicates += pageDuplicates;
          if (pageCommit) lastCommit = pageCommit;
        }

        const nextState = computeNextStreamState(cur, { nodes, pageInfo });
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: streamName,
          state: nextState,
          created: pageCreated,
          duplicates: pageDuplicates,
          commit: pageCommit,
        });
        if (cp.stale) {
          return { aborted: true, reason: "config_changed", pages, fetched, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit };
        }
        streams[streamName] = nextState;

        if (nextState.hasMore) {
          queue.push(streamName);
        }
      }

      const hasMore = Boolean(
        queue.length > 0 ||
        (config.includeIssues && streams.issues?.cursor) ||
        (config.includeDocs && streams.docs?.cursor),
      );
      const finished = await job.call("finish_sync", { revision, runId, hasMore, commit: lastCommit, nextStream });
      if (finished.stale) {
        return { aborted: true, reason: "config_changed", pages, fetched, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit };
      }
      return {
        pages,
        fetched,
        created: totalCreated,
        duplicates: totalDuplicates,
        commit: lastCommit,
        hasMore,
        cursors: {
          issuesSince: streams.issues?.since ?? null,
          docsSince: streams.docs?.since ?? null,
        },
      };
    } catch (err) {
      const msg = summarizeError(err);
      await job.call("record_error", { revision, runId, error: msg });
      throw new Error(msg);
    }
  }
}
