// Google Chute (FIN-1120): private (`only_you`) chute that captures messages
// from one selected Gmail label and/or files from one selected Google Drive
// folder into a Brain's `<wiki>/raw/gmail/` and `<wiki>/raw/gdrive/` archives
// via FIN-1121 `job.invoke(brain, "ingest")`.
//
// Security & CASA posture (docs/security/google-oauth.md, prompt-injection.md):
// - Strictly read-only HTTP GET calls to `gmail.googleapis.com` and
//   `www.googleapis.com` through a lent Google connected account (`GOOGLE_TOKEN`,
//   FIN-1101). Never sends, modifies, trashes, or writes back to Google.
// - Both `discover` and `sync` are `ephemeral: true` jobs so final job outputs
//   are never retained for 30 days in `runs.output` (note: in-flight job step
//   rows live only until the run finishes and are deleted on completion).
// - Chute application SQLite (`kv`) stores ONLY configuration, revisioned
//   cursors/in-progress page IDs, picker label/folder metadata, and sync
//   counters — never email bodies or Drive contents.
// - All captured markdown is tagged as untrusted external content with
//   guaranteed opening and closing boundary markers for Gardener agents.

import { DurableObject } from "cloudflare:workers";
import {
  DRIVE_CHANGES_PAGE_SIZE,
  DRIVE_PAGE_SIZE,
  GMAIL_HISTORY_PAGE_SIZE,
  GMAIL_PAGE_SIZE,
  GOOGLE_FOLDER_MIME,
  GOOGLE_PLACEHOLDER,
  MAX_FETCH_BYTES_PER_RUN,
  MAX_PAGES_PER_STREAM_PER_RUN,
  MAX_STEPS_PER_RUN,
  PAGE_PROCESSED_IDS_MAX,
  buildDriveAboutRequest,
  buildDriveChangesRequest,
  buildDriveExportRequest,
  buildDriveFileMetaRequest,
  buildDriveFolderFilesRequest,
  buildDriveFoldersListRequest,
  buildDriveMediaRequest,
  buildDriveRootMetaRequest,
  buildDriveStartPageTokenRequest,
  buildGmailAttachmentGetRequest,
  buildGmailHistoryRequest,
  buildGmailLabelsRequest,
  buildGmailMessageGetRequest,
  buildGmailMessagesListRequest,
  buildGmailProfileRequest,
  classifyDriveFile,
  decodeBase64UrlUtf8,
  detectRateLimitBackoffMs,
  emptyDriveState,
  emptyGmailState,
  extractGmailPayload,
  extractGoogleErrorInfo,
  isBatchConfirmed,
  isExpiredDriveTokenError,
  isExpiredGmailHistoryError,
  isOversizedFetchError,
  normalizeDriveFile,
  normalizeDriveFolders,
  normalizeGmailMessage,
  partitionIngestBatches,
  sortGmailLabels,
  summarizeError,
  utf8Bytes,
  validateConfig,
} from "./applib/google.mjs";

const SYNC_STALE_MS = 5 * 60 * 1000;

function hasBudget(budget, minSteps = 6) {
  return budget.steps + minSteps <= MAX_STEPS_PER_RUN && budget.bytes < MAX_FETCH_BYTES_PER_RUN;
}

async function googleFetch(job, req, budget, { expectJson = true } = {}) {
  if (!req || req.init?.method !== "GET") {
    throw new Error("Google Chute only permits read-only GET requests");
  }
  budget.steps += 1;
  const resp = await job.fetch(req.url, req.init);
  const rawText = resp.text();
  budget.bytes += utf8Bytes(rawText);
  if (!resp.ok) {
    const info = extractGoogleErrorInfo(resp.status, rawText, resp.headers);
    const err = new Error(info.summary);
    err.status = info.status;
    err.reason = info.reason;
    err.googleMessage = info.message;
    err.isRateLimit = info.isRateLimit;
    err.backoffMs = info.backoffMs;
    throw err;
  }
  if (!expectJson) {
    return rawText;
  }
  try {
    return rawText ? JSON.parse(rawText) : {};
  } catch {
    throw new Error("Google API returned invalid JSON");
  }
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

  #cursors() {
    const saved = this.#get("cursors") || {};
    return {
      accountEmail: typeof saved.accountEmail === "string" && saved.accountEmail ? saved.accountEmail : null,
      rootFolderId: typeof saved.rootFolderId === "string" && saved.rootFolderId ? saved.rootFolderId : null,
      gmail: { ...emptyGmailState(), ...(saved.gmail || {}) },
      gdrive: { ...emptyDriveState(), ...(saved.gdrive || {}) },
    };
  }

  #telemetry() {
    const saved = this.#get("telemetry") || {};
    const now = Date.now();
    const syncing = Boolean(saved.syncing && saved.syncStartedAt && now - saved.syncStartedAt < SYNC_STALE_MS);
    const backoffUntil = Number(saved.backoffUntil ?? 0);
    return {
      syncing,
      syncRunId: syncing ? (saved.syncRunId ?? null) : null,
      syncStartedAt: saved.syncStartedAt ?? null,
      lastSyncAt: saved.lastSyncAt ?? null,
      lastSuccessAt: saved.lastSuccessAt ?? null,
      lastCommit: saved.lastCommit ?? null,
      totalCreated: Number(saved.totalCreated ?? 0),
      totalDuplicates: Number(saved.totalDuplicates ?? 0),
      totalSkipped: Number(saved.totalSkipped ?? 0),
      syncCount: Number(saved.syncCount ?? 0),
      hasMore: Boolean(saved.hasMore),
      backoffUntil: backoffUntil > now ? backoffUntil : null,
      lastError: saved.lastError ?? null,
      discoverError: saved.discoverError ?? null,
      nextStream: Number(saved.nextStream ?? 0) % 2,
    };
  }

  // Allow this run to proceed only when the config revision has not changed
  // AND no *other* active run holds the sync lease. This also allows explicit
  // operator replay of a failed run (whose own earlier record_error cleared
  // `syncing`) while still blocking stale revisions and overlapping runs.
  #leaseMatches(revision, runId) {
    if (this.#revision() !== revision) return false;
    const t = this.#telemetry();
    if (t.syncing && t.syncRunId !== null && t.syncRunId !== runId) {
      return false;
    }
    return true;
  }

  status() {
    const t = this.#telemetry();
    const cursors = this.#cursors();
    return {
      readOnly: true,
      ephemeralJobs: true,
      provider: "google",
      placeholder: GOOGLE_PLACEHOLDER,
      revision: this.#revision(),
      config: this.#get("config"),
      cursors: {
        accountEmail: cursors.accountEmail,
        gmail: cursors.gmail,
        gdrive: cursors.gdrive,
      },
      catalog: this.#get("catalog"),
      telemetry: {
        syncing: t.syncing,
        syncStartedAt: t.syncStartedAt,
        lastSyncAt: t.lastSyncAt,
        lastSuccessAt: t.lastSuccessAt,
        lastCommit: t.lastCommit,
        totalCreated: t.totalCreated,
        totalDuplicates: t.totalDuplicates,
        totalSkipped: t.totalSkipped,
        syncCount: t.syncCount,
        hasMore: t.hasMore,
        backoffUntil: t.backoffUntil,
        lastError: t.lastError,
        discoverError: t.discoverError,
      },
    };
  }

  configure(input, call) {
    const catalog = this.#get("catalog");
    const existingCursors = this.#cursors();
    const knownRoot = catalog?.rootFolderId || existingCursors.rootFolderId || null;
    const next = validateConfig(input, knownRoot);
    const prev = this.#get("config");
    const destChanged = !prev || prev.brain !== next.brain || prev.wiki !== next.wiki;
    const gmailChanged = destChanged || prev?.gmail?.labelId !== next.gmail?.labelId;
    const driveChanged = destChanged || prev?.gdrive?.folderId !== next.gdrive?.folderId;
    const resetAll = input.resetCursors === true;

    const cursors = this.#cursors();
    if (resetAll || gmailChanged) {
      cursors.gmail = emptyGmailState();
    }
    if (resetAll || driveChanged) {
      cursors.gdrive = emptyDriveState();
    }

    this.#set("config", next);
    this.#set("cursors", cursors);
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    this.#set("telemetry", {
      ...t,
      syncing: false,
      syncRunId: null,
      syncStartedAt: null,
      hasMore: resetAll || gmailChanged || driveChanged ? false : t.hasMore,
      backoffUntil: null,
      lastError: null,
      nextStream: 0,
    });
    call.publish("state", {
      event: "configured",
      revision: rev,
      gmailLabelId: next.gmail?.labelId ?? null,
      driveFolderId: next.gdrive?.folderId ?? null,
      brain: next.brain,
      wiki: next.wiki,
      enabled: next.enabled,
    }, "state");
    return this.status();
  }

  clear_config(_input, call) {
    const prev = this.#cursors();
    this.#set("config", null);
    this.#set("cursors", {
      accountEmail: prev.accountEmail,
      rootFolderId: prev.rootFolderId,
      gmail: emptyGmailState(),
      gdrive: emptyDriveState(),
    });
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    this.#set("telemetry", {
      ...t,
      syncing: false,
      syncRunId: null,
      syncStartedAt: null,
      hasMore: false,
      backoffUntil: null,
      lastError: null,
      nextStream: 0,
    });
    call.publish("state", { event: "cleared", revision: rev }, "state");
    return this.status();
  }

  reset_cursors(_input, call) {
    const prev = this.#cursors();
    this.#set("cursors", {
      accountEmail: prev.accountEmail,
      rootFolderId: prev.rootFolderId,
      gmail: emptyGmailState(),
      gdrive: emptyDriveState(),
    });
    const rev = this.#bumpRevision();
    const t = this.#telemetry();
    this.#set("telemetry", {
      ...t,
      syncing: false,
      syncRunId: null,
      syncStartedAt: null,
      hasMore: false,
      backoffUntil: null,
      lastError: null,
      nextStream: 0,
    });
    call.publish("state", { event: "cursors_reset", revision: rev }, "state");
    return this.status();
  }

  save_catalog(input, call) {
    const catalog = {
      accountEmail: typeof input.accountEmail === "string" && input.accountEmail ? input.accountEmail : null,
      rootFolderId: typeof input.rootFolderId === "string" && input.rootFolderId ? input.rootFolderId : null,
      labels: Array.isArray(input.labels) ? input.labels : [],
      folders: Array.isArray(input.folders) ? input.folders : [],
      gmailScopeOk: Boolean(input.gmailScopeOk),
      driveScopeOk: Boolean(input.driveScopeOk),
      gmailNote: typeof input.gmailNote === "string" && input.gmailNote ? input.gmailNote.slice(0, 240) : null,
      driveNote: typeof input.driveNote === "string" && input.driveNote ? input.driveNote.slice(0, 240) : null,
      fetchedAt: Date.now(),
    };
    this.#set("catalog", catalog);
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, discoverError: null });
    call.publish("state", { event: "discovered", labels: catalog.labels.length, folders: catalog.folders.length }, "state");
    return catalog;
  }

  record_discover_error({ error }, call) {
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, discoverError: String(error || "Discovery failed").slice(0, 280) });
    call.publish("state", { event: "discover_error" }, "state");
    return { ok: true };
  }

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
    if (t.backoffUntil && t.backoffUntil > now && force !== true) {
      return { acquired: false, reason: "backoff", backoffUntil: t.backoffUntil };
    }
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
      backoffUntil: force ? null : t.backoffUntil,
      lastError: null,
    });
    call.publish("state", { event: "sync_started", at: now }, "state");
    return {
      acquired: true,
      revision,
      config,
      cursors: this.#cursors(),
      nextStream: t.nextStream,
    };
  }

  check_lease({ revision, runId }) {
    return { ok: this.#leaseMatches(revision, runId) };
  }

  // Record the connected Google account identity and canonical Drive root ID.
  // If GOOGLE_TOKEN was re-lent to a different Google account, reset stale
  // cursors automatically so old historyId/change tokens are never sent to it.
  sync_account({ revision, runId, accountEmail = null, rootFolderId = null }, call) {
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const cursors = this.#cursors();
    const nextEmail = typeof accountEmail === "string" && accountEmail.trim()
      ? accountEmail.trim().toLowerCase()
      : null;
    const nextRoot = typeof rootFolderId === "string" && rootFolderId.trim()
      ? rootFolderId.trim()
      : null;
    const switched = Boolean(nextEmail && cursors.accountEmail && cursors.accountEmail !== nextEmail);
    if (switched) {
      cursors.gmail = emptyGmailState();
      cursors.gdrive = emptyDriveState();
    }
    if (nextEmail) cursors.accountEmail = nextEmail;
    if (nextRoot) cursors.rootFolderId = nextRoot;
    this.#set("cursors", cursors);
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, syncing: true, syncRunId: runId, syncStartedAt: Date.now() });
    if (switched) {
      call.publish("state", { event: "account_switched" }, "state");
    }
    return { stale: false, switched, cursors };
  }

  checkpoint_stream({ revision, runId, stream, state, created = 0, duplicates = 0, skipped = 0, skippedNote = null, commit = null }, call) {
    if (stream !== "gmail" && stream !== "gdrive") {
      throw new Error(`unknown stream: ${stream}`);
    }
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const now = Date.now();
    const cursors = this.#cursors();
    const processed = Array.isArray(state.pageProcessedIds)
      ? state.pageProcessedIds.filter((id) => typeof id === "string" && id).slice(-PAGE_PROCESSED_IDS_MAX)
      : [];
    if (stream === "gmail") {
      cursors.gmail = {
        ...emptyGmailState(),
        ...state,
        pageProcessedIds: processed,
        lastSyncedAt: now,
      };
    } else {
      const prev = cursors.gdrive;
      cursors.gdrive = {
        ...emptyDriveState(),
        ...state,
        pageProcessedIds: processed,
        lastSyncedAt: now,
        skippedCount: Number(prev.skippedCount ?? 0) + Number(skipped ?? 0),
        lastSkippedNote: skippedNote || prev.lastSkippedNote || null,
      };
    }
    this.#set("cursors", cursors);
    const t = this.#telemetry();
    const hasMore = Boolean(
      cursors.gmail.backfillPageToken ||
      cursors.gmail.historyPageToken ||
      cursors.gmail.pageProcessedIds.length > 0 ||
      cursors.gdrive.backfillPageToken ||
      cursors.gdrive.pageProcessedIds.length > 0,
    );
    const nextTelemetry = {
      ...t,
      syncing: true,
      syncRunId: runId,
      syncStartedAt: now,
      totalCreated: t.totalCreated + Number(created || 0),
      totalDuplicates: t.totalDuplicates + Number(duplicates || 0),
      totalSkipped: t.totalSkipped + Number(skipped || 0),
      lastCommit: commit || t.lastCommit,
      hasMore,
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "checkpoint", stream, created, duplicates, skipped, hasMore }, "state");
    return { stale: false, cursors, telemetry: nextTelemetry };
  }

  reset_stream_cursor({ revision, runId, stream }, call) {
    if (stream !== "gmail" && stream !== "gdrive") {
      throw new Error(`unknown stream: ${stream}`);
    }
    if (!this.#leaseMatches(revision, runId)) {
      return { stale: true };
    }
    const cursors = this.#cursors();
    if (stream === "gmail") {
      cursors.gmail = emptyGmailState();
    } else {
      cursors.gdrive = {
        ...emptyDriveState(),
        skippedCount: cursors.gdrive.skippedCount,
        lastSkippedNote: cursors.gdrive.lastSkippedNote,
      };
    }
    this.#set("cursors", cursors);
    const t = this.#telemetry();
    this.#set("telemetry", { ...t, syncing: true, syncRunId: runId, syncStartedAt: Date.now() });
    call.publish("state", { event: "cursor_expired_reset", stream }, "state");
    return { stale: false, state: cursors[stream] };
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
      backoffUntil: null,
      lastError: null,
      nextStream: Number(nextStream || 0) % 2,
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "sync_finished", hasMore: nextTelemetry.hasMore, commit: nextTelemetry.lastCommit }, "state");
    return { stale: false, telemetry: nextTelemetry };
  }

  record_error({ revision, runId, error, backoffMs = null }, call) {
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
      backoffUntil: backoffMs && Number(backoffMs) > 0 ? now + Number(backoffMs) : t.backoffUntil,
      lastError: String(error || "Sync failed").slice(0, 280),
    };
    this.#set("telemetry", nextTelemetry);
    call.publish("state", { event: "sync_error" }, "state");
    return { stale: false, telemetry: nextTelemetry };
  }

  // Ephemeral read-only discovery job: lists Gmail labels and Google Drive
  // folders from the owner's lent Google connection (GOOGLE_TOKEN).
  async discover(_input, job) {
    const budget = { steps: 0, bytes: 0 };
    let accountEmail = null;
    let rootFolderId = null;
    let labels = [];
    let folders = [];
    let gmailScopeOk = false;
    let driveScopeOk = false;
    let gmailNote = null;
    let driveNote = null;

    try {
      const profile = await googleFetch(job, buildGmailProfileRequest(), budget);
      if (typeof profile?.emailAddress === "string" && profile.emailAddress) {
        accountEmail = profile.emailAddress;
      }
      const lblData = await googleFetch(job, buildGmailLabelsRequest(), budget);
      labels = sortGmailLabels(lblData?.labels);
      gmailScopeOk = true;
    } catch (err) {
      gmailNote = summarizeError(err);
    }

    try {
      if (!accountEmail) {
        try {
          const about = await googleFetch(job, buildDriveAboutRequest(), budget);
          if (typeof about?.user?.emailAddress === "string" && about.user.emailAddress) {
            accountEmail = about.user.emailAddress;
          }
        } catch {
          // Non-fatal; folders list below is the scope check.
        }
      }
      try {
        const rootMeta = await googleFetch(job, buildDriveRootMetaRequest(), budget);
        if (typeof rootMeta?.id === "string" && rootMeta.id) {
          rootFolderId = rootMeta.id;
        }
      } catch {
        // Non-fatal during discovery; enforced again during Drive sync.
      }
      const folderData = await googleFetch(job, buildDriveFoldersListRequest(), budget);
      folders = normalizeDriveFolders(folderData?.files, rootFolderId);
      driveScopeOk = true;
    } catch (err) {
      driveNote = summarizeError(err);
    }

    if (!gmailScopeOk && !driveScopeOk) {
      const msg = gmailNote || driveNote || "Could not reach Gmail or Google Drive with GOOGLE_TOKEN.";
      await job.call("record_discover_error", { error: msg });
      throw new Error(msg);
    }

    await job.call("save_catalog", {
      accountEmail,
      rootFolderId,
      labels,
      folders,
      gmailScopeOk,
      driveScopeOk,
      gmailNote,
      driveNote,
    });
    return {
      accountEmail,
      labelsCount: labels.length,
      foldersCount: folders.length,
      gmailScopeOk,
      driveScopeOk,
    };
  }

  // Deliver normalized items to Brain via `job.invoke(brain, "ingest", { items }, { wait: true })`
  // with pre-flight lease check and strict delivery confirmation.
  async #deliverBatches(job, { revision, runId, brain, items, budget }) {
    if (!items || items.length === 0) {
      return { stale: false, created: 0, duplicates: 0, commit: null };
    }
    const batches = partitionIngestBatches(items);
    let created = 0;
    let duplicates = 0;
    let lastCommit = null;

    for (const batch of batches) {
      budget.steps += 1;
      const lease = await job.call("check_lease", { revision, runId });
      if (!lease?.ok) {
        return { stale: true, created, duplicates, commit: lastCommit };
      }
      budget.steps += 1;
      const res = await job.invoke(brain, "ingest", { items: batch }, { wait: true });
      budget.bytes += utf8Bytes(JSON.stringify(res ?? {}));
      if (!isBatchConfirmed(res, batch.length)) {
        const rejectedEntry = Array.isArray(res?.items) ? res.items.find((i) => i?.status === "rejected") : null;
        const why = rejectedEntry?.reason || `Brain ingest rejected ${res?.rejected ?? "items"} item(s)`;
        throw new Error(why);
      }
      created += Number(res.created ?? 0);
      duplicates += Number(res.skipped_duplicate ?? 0);
      if (typeof res.commit === "string" && res.commit) {
        lastCommit = res.commit;
      }
    }
    return { stale: false, created, duplicates, commit: lastCommit };
  }

  // Fetch & normalize Gmail messages from one page while respecting per-item
  // step & byte budgets. Never silently drops a message's attachments when
  // budget runs out: stops BEFORE emitting an incomplete message and returns
  // `incomplete: true` plus `processedIds` for completed messages so the next
  // tick resumes cleanly from the remaining IDs on the same page.
  async #fetchAndNormalizeGmailMessages(job, messageIds, { labelId, labelName, wiki, origin, alreadyProcessed, budget }) {
    const items = [];
    const newlyProcessed = [];
    let incomplete = false;
    let attemptsThisCall = 0;

    for (const msgId of messageIds) {
      if (alreadyProcessed.has(msgId)) continue;
      if (attemptsThisCall > 0 && !hasBudget(budget, 8)) {
        incomplete = true;
        break;
      }
      attemptsThisCall += 1;

      let msg;
      try {
        msg = await googleFetch(job, buildGmailMessageGetRequest(msgId), budget);
      } catch (err) {
        if (Number(err?.status) === 404) {
          newlyProcessed.push(msgId);
          continue;
        }
        throw err;
      }
      if (!msg || typeof msg.id !== "string") {
        newlyProcessed.push(msgId);
        continue;
      }
      // Defense in depth: strictly require the selected label on the message.
      if (!Array.isArray(msg.labelIds) || !msg.labelIds.includes(labelId)) {
        newlyProcessed.push(msgId);
        continue;
      }

      const extracted = extractGmailPayload(msg.payload);
      const remoteParts = [
        ...extracted.bodyAttachments.map((b) => ({ attachmentId: b.attachmentId, required: true })),
        ...extracted.safeAttachments
          .filter((a) => a.inlineText == null && a.attachmentId)
          .map((a) => ({ attachmentId: a.attachmentId, required: true })),
      ];

      // If fetching all attachments for this message would exceed our run
      // budget (and we already completed at least one message this run), defer
      // the whole message cleanly to the next tick instead of silently omitting
      // its attachments.
      if (remoteParts.length > 0 && attemptsThisCall > 1 && !hasBudget(budget, remoteParts.length + 5)) {
        incomplete = true;
        break;
      }

      const fetchedAttachments = {};
      let deferredForBudget = false;
      for (const part of remoteParts) {
        if (attemptsThisCall > 1 && !hasBudget(budget, 4)) {
          deferredForBudget = true;
          break;
        }
        try {
          const attResp = await googleFetch(job, buildGmailAttachmentGetRequest(msg.id, part.attachmentId), budget);
          if (typeof attResp?.data === "string" && attResp.data) {
            fetchedAttachments[part.attachmentId] = decodeBase64UrlUtf8(attResp.data);
          }
        } catch (err) {
          if (Number(err?.status) === 404 || isOversizedFetchError(err)) continue;
          throw err;
        }
      }
      if (deferredForBudget) {
        incomplete = true;
        break;
      }

      items.push(normalizeGmailMessage(msg, { wiki, labelId, labelName, origin, fetchedAttachments }));
      newlyProcessed.push(msgId);
    }

    return { items, newlyProcessed, incomplete };
  }

  async #syncGmail(job, { revision, runId, config, state, cursorsMeta, budget }) {
    const { labelId, labelName } = config.gmail;
    let cur = { ...state };
    let totalCreated = 0;
    let totalDuplicates = 0;
    let lastCommit = null;
    let hasMore = false;
    let pagesDone = 0;

    // Verify account identity on every Gmail sync (1 cheap GET) so re-lending a
    // different Google account automatically resets stale cursors.
    const profile = await googleFetch(job, buildGmailProfileRequest(), budget);
    const profileEmail = typeof profile?.emailAddress === "string" ? profile.emailAddress : null;
    const profileHistoryId = typeof profile?.historyId === "string" && /^\d+$/.test(profile.historyId)
      ? profile.historyId
      : null;

    if (profileEmail && profileEmail.toLowerCase() !== (cursorsMeta.accountEmail || "")) {
      budget.steps += 1;
      const acct = await job.call("sync_account", { revision, runId, accountEmail: profileEmail });
      if (acct?.stale) return { stale: true, created: 0, duplicates: 0, commit: null, hasMore: false };
      cursorsMeta.accountEmail = acct.cursors.accountEmail;
      if (acct.switched) {
        cur = emptyGmailState();
      }
    }

    // 1. Incremental Gmail History sync when we hold a valid historyId and no active backfill.
    if (cur.historyId && !cur.backfillPageToken) {
      let expired = false;
      while (pagesDone < MAX_PAGES_PER_STREAM_PER_RUN && hasBudget(budget, 10)) {
        const startId = cur.historyBaseId || cur.historyId;
        let page;
        try {
          page = await googleFetch(
            job,
            buildGmailHistoryRequest(startId, labelId, {
              pageToken: cur.historyPageToken || null,
              maxResults: GMAIL_HISTORY_PAGE_SIZE,
            }),
            budget,
          );
        } catch (err) {
          if (isExpiredGmailHistoryError(err)) {
            budget.steps += 1;
            const reset = await job.call("reset_stream_cursor", { revision, runId, stream: "gmail" });
            if (reset?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
            cur = emptyGmailState();
            expired = true;
            break;
          }
          throw err;
        }

        pagesDone += 1;
        const idSet = new Set();
        for (const h of Array.isArray(page?.history) ? page.history : []) {
          for (const added of Array.isArray(h?.messagesAdded) ? h.messagesAdded : []) {
            const m = added?.message;
            if (m?.id && (!Array.isArray(m.labelIds) || m.labelIds.includes(labelId))) {
              idSet.add(m.id);
            }
          }
          for (const labeled of Array.isArray(h?.labelsAdded) ? h.labelsAdded : []) {
            const m = labeled?.message;
            const addedLabels = Array.isArray(labeled?.labelIds) ? labeled.labelIds : [];
            if (m?.id && (addedLabels.length === 0 || addedLabels.includes(labelId))) {
              idSet.add(m.id);
            }
          }
        }

        const alreadyProcessed = new Set(Array.isArray(cur.pageProcessedIds) ? cur.pageProcessedIds : []);
        const { items, newlyProcessed, incomplete } = await this.#fetchAndNormalizeGmailMessages(
          job,
          [...idSet],
          { labelId, labelName, wiki: config.wiki, origin: job.fragment, alreadyProcessed, budget },
        );

        const delivered = await this.#deliverBatches(job, {
          revision,
          runId,
          brain: config.brain,
          items,
          budget,
        });
        if (delivered.stale) {
          return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
        }
        totalCreated += delivered.created;
        totalDuplicates += delivered.duplicates;
        if (delivered.commit) lastCommit = delivered.commit;

        if (incomplete) {
          // Mid-page budget cap reached: checkpoint completed IDs WITHOUT advancing cursor.
          const nextProcessed = [...alreadyProcessed, ...newlyProcessed].slice(-PAGE_PROCESSED_IDS_MAX);
          const nextState = {
            ...cur,
            historyBaseId: startId,
            pageProcessedIds: nextProcessed,
            lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
          };
          budget.steps += 1;
          const cp = await job.call("checkpoint_stream", {
            revision,
            runId,
            stream: "gmail",
            state: nextState,
            created: delivered.created,
            duplicates: delivered.duplicates,
            commit: delivered.commit,
          });
          if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
          cur = nextState;
          hasMore = true;
          break;
        }

        // Advance historyId ONLY to the history.list response's historyId (never
        // to individual fetched message.historyId) so concurrent changes are never skipped.
        const pageHistoryId = typeof page?.historyId === "string" && /^\d+$/.test(page.historyId)
          ? page.historyId
          : null;
        if (typeof page?.nextPageToken === "string" && page.nextPageToken) {
          const nextState = {
            ...cur,
            historyBaseId: startId,
            historyPageToken: page.nextPageToken,
            pageProcessedIds: [],
            lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
          };
          budget.steps += 1;
          const cp = await job.call("checkpoint_stream", {
            revision,
            runId,
            stream: "gmail",
            state: nextState,
            created: delivered.created,
            duplicates: delivered.duplicates,
            commit: delivered.commit,
          });
          if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
          cur = nextState;
          if (pagesDone >= MAX_PAGES_PER_STREAM_PER_RUN || !hasBudget(budget, 10)) {
            hasMore = true;
            break;
          }
        } else {
          const nextState = {
            historyId: pageHistoryId || cur.historyId,
            historyPageToken: null,
            historyBaseId: null,
            backfillPageToken: null,
            backfillHistoryId: null,
            pageProcessedIds: [],
            lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
          };
          budget.steps += 1;
          const cp = await job.call("checkpoint_stream", {
            revision,
            runId,
            stream: "gmail",
            state: nextState,
            created: delivered.created,
            duplicates: delivered.duplicates,
            commit: delivered.commit,
          });
          if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
          cur = nextState;
          break;
        }
      }
      if (!expired) {
        return { stale: false, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore };
      }
    }

    // 2. Bounded paginated backfill for the selected Gmail label.
    // Preserve the pre-list baseline `backfillHistoryId` (captured BEFORE listing
    // page 1) unchanged across all backfill pages so any message arriving during
    // a multi-page backfill is guaranteed to be caught by the first incremental sync.
    if (!cur.backfillHistoryId && profileHistoryId) {
      cur = { ...cur, backfillHistoryId: profileHistoryId };
    }

    while (pagesDone < MAX_PAGES_PER_STREAM_PER_RUN && hasBudget(budget, 10)) {
      const page = await googleFetch(
        job,
        buildGmailMessagesListRequest(labelId, {
          pageToken: cur.backfillPageToken || null,
          maxResults: GMAIL_PAGE_SIZE,
        }),
        budget,
      );
      pagesDone += 1;
      const ids = (Array.isArray(page?.messages) ? page.messages : [])
        .map((m) => m?.id)
        .filter((id) => typeof id === "string" && id.length > 0);

      const alreadyProcessed = new Set(Array.isArray(cur.pageProcessedIds) ? cur.pageProcessedIds : []);
      const { items, newlyProcessed, incomplete } = await this.#fetchAndNormalizeGmailMessages(
        job,
        ids,
        { labelId, labelName, wiki: config.wiki, origin: job.fragment, alreadyProcessed, budget },
      );

      const delivered = await this.#deliverBatches(job, {
        revision,
        runId,
        brain: config.brain,
        items,
        budget,
      });
      if (delivered.stale) {
        return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
      }
      totalCreated += delivered.created;
      totalDuplicates += delivered.duplicates;
      if (delivered.commit) lastCommit = delivered.commit;

      if (incomplete) {
        const nextProcessed = [...alreadyProcessed, ...newlyProcessed].slice(-PAGE_PROCESSED_IDS_MAX);
        const nextState = {
          historyId: null,
          historyPageToken: null,
          historyBaseId: null,
          backfillPageToken: cur.backfillPageToken || null,
          backfillHistoryId: cur.backfillHistoryId || profileHistoryId,
          pageProcessedIds: nextProcessed,
          lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gmail",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
        cur = nextState;
        hasMore = true;
        break;
      }

      const baselineHistoryId = cur.backfillHistoryId || profileHistoryId;
      if (typeof page?.nextPageToken === "string" && page.nextPageToken) {
        const nextState = {
          historyId: null,
          historyPageToken: null,
          historyBaseId: null,
          backfillPageToken: page.nextPageToken,
          backfillHistoryId: baselineHistoryId,
          pageProcessedIds: [],
          lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gmail",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
        cur = nextState;
        if (pagesDone >= MAX_PAGES_PER_STREAM_PER_RUN || !hasBudget(budget, 10)) {
          hasMore = true;
          break;
        }
      } else {
        const nextState = {
          historyId: baselineHistoryId,
          historyPageToken: null,
          historyBaseId: null,
          backfillPageToken: null,
          backfillHistoryId: null,
          pageProcessedIds: [],
          lastMessageCount: Number(cur.lastMessageCount ?? 0) + items.length,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gmail",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore: false };
        cur = nextState;
        break;
      }
    }

    return { stale: false, created: totalCreated, duplicates: totalDuplicates, commit: lastCommit, hasMore };
  }

  async #fetchAndNormalizeDriveFiles(job, files, { folderId, folderName, wiki, origin, alreadyProcessed, budget }) {
    const items = [];
    const newlyProcessed = [];
    let skipped = 0;
    let skippedNote = null;
    let maxModified = null;
    let incomplete = false;
    let attemptsThisCall = 0;

    for (const file of files) {
      if (!file || typeof file.id !== "string") continue;
      if (alreadyProcessed.has(file.id)) continue;
      // Defense in depth: strictly require the file to be directly inside the configured folder.
      if (file.trashed === true || !Array.isArray(file.parents) || !file.parents.includes(folderId)) {
        newlyProcessed.push(file.id);
        continue;
      }

      const plan = classifyDriveFile(file);
      if (plan.action === "skip") {
        skipped += 1;
        skippedNote = `Skipped ${file.name || file.id}: ${plan.reason}`;
        newlyProcessed.push(file.id);
        continue;
      }

      // Per-item budget check so multi-file pages can NEVER overflow 4 MiB or 256 steps.
      if (attemptsThisCall > 0 && !hasBudget(budget, 6)) {
        incomplete = true;
        break;
      }
      attemptsThisCall += 1;

      if (typeof file.modifiedTime === "string" && (!maxModified || file.modifiedTime > maxModified)) {
        maxModified = file.modifiedTime;
      }

      let rawContent = "";
      try {
        if (plan.action === "export") {
          try {
            rawContent = await googleFetch(job, buildDriveExportRequest(file.id, plan.exportMime), budget, { expectJson: false });
          } catch (err) {
            const st = Number(err?.status);
            if (plan.fallbackMime && (st === 400 || st === 406 || st === 415)) {
              rawContent = await googleFetch(job, buildDriveExportRequest(file.id, plan.fallbackMime), budget, { expectJson: false });
            } else {
              throw err;
            }
          }
        } else {
          rawContent = await googleFetch(job, buildDriveMediaRequest(file.id), budget, { expectJson: false });
        }
      } catch (err) {
        const st = Number(err?.status);
        if (st === 404) {
          skipped += 1;
          skippedNote = `Skipped ${file.name || file.id}: file disappeared during sync`;
          newlyProcessed.push(file.id);
          continue;
        }
        if (isOversizedFetchError(err) || (st === 403 && /exportSizeLimitExceeded|fileNotDownloadable/i.test(String(err?.reason || "")))) {
          skipped += 1;
          skippedNote = `Skipped ${file.name || file.id}: exceeds platform fetch/export size cap`;
          newlyProcessed.push(file.id);
          continue;
        }
        throw err;
      }

      items.push(normalizeDriveFile(file, rawContent, plan, { wiki, folderId, folderName, origin }));
      newlyProcessed.push(file.id);
    }

    return { items, newlyProcessed, skipped, skippedNote, maxModified, incomplete };
  }

  async #syncDrive(job, { revision, runId, config, state, cursorsMeta, budget }) {
    const { folderId, folderName } = config.gdrive;
    let cur = { ...state };
    let totalCreated = 0;
    let totalDuplicates = 0;
    let totalSkipped = 0;
    let lastCommit = null;
    let hasMore = false;
    let pagesDone = 0;

    // 0. Enforce account identity and canonical Drive root exclusion (even if the
    //    owner pasted their Drive root's opaque ID instead of the "root" alias).
    let rootFolderId = cursorsMeta.rootFolderId;
    let driveEmail = null;
    if (!cursorsMeta.accountEmail) {
      try {
        const about = await googleFetch(job, buildDriveAboutRequest(), budget);
        if (typeof about?.user?.emailAddress === "string" && about.user.emailAddress) {
          driveEmail = about.user.emailAddress;
        }
      } catch {
        // Non-fatal if about is unavailable; root check below still runs.
      }
    }
    const rootMeta = await googleFetch(job, buildDriveRootMetaRequest(), budget);
    if (typeof rootMeta?.id === "string" && rootMeta.id) {
      rootFolderId = rootMeta.id;
    }
    if (rootFolderId && folderId === rootFolderId) {
      throw new Error("Selected Google Drive folder is your account's Drive root; pick a specific subfolder instead.");
    }
    if ((driveEmail && driveEmail.toLowerCase() !== (cursorsMeta.accountEmail || "")) || (rootFolderId && rootFolderId !== cursorsMeta.rootFolderId)) {
      budget.steps += 1;
      const acct = await job.call("sync_account", { revision, runId, accountEmail: driveEmail, rootFolderId });
      if (acct?.stale) return { stale: true, created: 0, duplicates: 0, skipped: 0, commit: null, hasMore: false };
      cursorsMeta.accountEmail = acct.cursors.accountEmail;
      cursorsMeta.rootFolderId = acct.cursors.rootFolderId;
      if (acct.switched) {
        cur = emptyDriveState();
      }
    }

    // Verify selected folder exists and is a non-trashed folder when starting fresh.
    if (!cur.changesPageToken && !cur.backfillPageToken) {
      const folderMeta = await googleFetch(job, buildDriveFileMetaRequest(folderId), budget);
      if (folderMeta?.trashed === true) {
        throw new Error("Selected Google Drive folder is in Trash; pick an active folder.");
      }
      if (folderMeta?.mimeType && folderMeta.mimeType !== GOOGLE_FOLDER_MIME) {
        throw new Error("Selected Google Drive ID is not a folder; pick a specific Drive folder.");
      }
    }

    // 1. Incremental Google Drive changes sync when we hold a changesPageToken and no active backfill.
    if (cur.changesPageToken && !cur.backfillPageToken) {
      let expired = false;
      while (pagesDone < MAX_PAGES_PER_STREAM_PER_RUN && hasBudget(budget, 10)) {
        let page;
        try {
          page = await googleFetch(
            job,
            buildDriveChangesRequest(cur.changesPageToken, { pageSize: DRIVE_CHANGES_PAGE_SIZE }),
            budget,
          );
        } catch (err) {
          if (isExpiredDriveTokenError(err)) {
            budget.steps += 1;
            const reset = await job.call("reset_stream_cursor", { revision, runId, stream: "gdrive" });
            if (reset?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
            cur = emptyDriveState();
            expired = true;
            break;
          }
          throw err;
        }

        pagesDone += 1;
        const byId = new Map();
        for (const ch of Array.isArray(page?.changes) ? page.changes : []) {
          if (ch?.removed === true) continue;
          const f = ch?.file;
          if (!f || typeof f.id !== "string" || f.trashed === true) continue;
          if (!Array.isArray(f.parents) || !f.parents.includes(folderId)) continue;
          byId.set(f.id, f);
        }

        const alreadyProcessed = new Set(Array.isArray(cur.pageProcessedIds) ? cur.pageProcessedIds : []);
        const { items, newlyProcessed, skipped, skippedNote, maxModified, incomplete } = await this.#fetchAndNormalizeDriveFiles(
          job,
          [...byId.values()],
          { folderId, folderName, wiki: config.wiki, origin: job.fragment, alreadyProcessed, budget },
        );

        const delivered = await this.#deliverBatches(job, {
          revision,
          runId,
          brain: config.brain,
          items,
          budget,
        });
        if (delivered.stale) {
          return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
        }
        totalCreated += delivered.created;
        totalDuplicates += delivered.duplicates;
        totalSkipped += skipped;
        if (delivered.commit) lastCommit = delivered.commit;

        const nextMod = maxModified && (!cur.lastModifiedTime || maxModified > cur.lastModifiedTime)
          ? maxModified
          : cur.lastModifiedTime;

        if (incomplete) {
          const nextProcessed = [...alreadyProcessed, ...newlyProcessed].slice(-PAGE_PROCESSED_IDS_MAX);
          const nextState = {
            changesPageToken: cur.changesPageToken,
            backfillPageToken: null,
            backfillStartToken: null,
            pageProcessedIds: nextProcessed,
            lastModifiedTime: nextMod,
          };
          budget.steps += 1;
          const cp = await job.call("checkpoint_stream", {
            revision,
            runId,
            stream: "gdrive",
            state: nextState,
            created: delivered.created,
            duplicates: delivered.duplicates,
            skipped,
            skippedNote,
            commit: delivered.commit,
          });
          if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
          cur = { ...cur, ...nextState };
          hasMore = true;
          break;
        }

        const nextToken = (typeof page?.nextPageToken === "string" && page.nextPageToken)
          ? page.nextPageToken
          : (typeof page?.newStartPageToken === "string" && page.newStartPageToken ? page.newStartPageToken : cur.changesPageToken);

        const nextState = {
          changesPageToken: nextToken,
          backfillPageToken: null,
          backfillStartToken: null,
          pageProcessedIds: [],
          lastModifiedTime: nextMod,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gdrive",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          skipped,
          skippedNote,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
        cur = { ...cur, ...nextState };

        if (typeof page?.nextPageToken === "string" && page.nextPageToken) {
          if (pagesDone >= MAX_PAGES_PER_STREAM_PER_RUN || !hasBudget(budget, 10)) {
            hasMore = true;
            break;
          }
        } else {
          break;
        }
      }
      if (!expired) {
        return { stale: false, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore };
      }
    }

    // 2. Bounded paginated backfill for files directly inside the selected Drive folder.
    if (!cur.backfillStartToken) {
      const tok = await googleFetch(job, buildDriveStartPageTokenRequest(), budget);
      if (typeof tok?.startPageToken === "string" && tok.startPageToken) {
        cur = { ...cur, backfillStartToken: tok.startPageToken };
      }
    }

    let backfillResetTried = false;
    while (pagesDone < MAX_PAGES_PER_STREAM_PER_RUN && hasBudget(budget, 10)) {
      let page;
      try {
        page = await googleFetch(
          job,
          buildDriveFolderFilesRequest(folderId, {
            pageToken: cur.backfillPageToken || null,
            pageSize: DRIVE_PAGE_SIZE,
          }),
          budget,
        );
      } catch (err) {
        if (cur.backfillPageToken && !backfillResetTried && isExpiredDriveTokenError(err)) {
          // Recover from an expired files.list backfill pageToken by restarting
          // bounded backfill cleanly from page 1 under the active lease.
          backfillResetTried = true;
          budget.steps += 1;
          const reset = await job.call("reset_stream_cursor", { revision, runId, stream: "gdrive" });
          if (reset?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
          cur = emptyDriveState();
          const tok = await googleFetch(job, buildDriveStartPageTokenRequest(), budget);
          if (typeof tok?.startPageToken === "string" && tok.startPageToken) {
            cur = { ...cur, backfillStartToken: tok.startPageToken };
          }
          continue;
        }
        throw err;
      }
      pagesDone += 1;
      const files = Array.isArray(page?.files) ? page.files : [];

      const alreadyProcessed = new Set(Array.isArray(cur.pageProcessedIds) ? cur.pageProcessedIds : []);
      const { items, newlyProcessed, skipped, skippedNote, maxModified, incomplete } = await this.#fetchAndNormalizeDriveFiles(
        job,
        files,
        { folderId, folderName, wiki: config.wiki, origin: job.fragment, alreadyProcessed, budget },
      );

      const delivered = await this.#deliverBatches(job, {
        revision,
        runId,
        brain: config.brain,
        items,
        budget,
      });
      if (delivered.stale) {
        return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
      }
      totalCreated += delivered.created;
      totalDuplicates += delivered.duplicates;
      totalSkipped += skipped;
      if (delivered.commit) lastCommit = delivered.commit;

      const nextMod = maxModified && (!cur.lastModifiedTime || maxModified > cur.lastModifiedTime)
        ? maxModified
        : cur.lastModifiedTime;

      if (incomplete) {
        const nextProcessed = [...alreadyProcessed, ...newlyProcessed].slice(-PAGE_PROCESSED_IDS_MAX);
        const nextState = {
          changesPageToken: null,
          backfillPageToken: cur.backfillPageToken || null,
          backfillStartToken: cur.backfillStartToken,
          pageProcessedIds: nextProcessed,
          lastModifiedTime: nextMod,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gdrive",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          skipped,
          skippedNote,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
        cur = { ...cur, ...nextState };
        hasMore = true;
        break;
      }

      if (typeof page?.nextPageToken === "string" && page.nextPageToken) {
        const nextState = {
          changesPageToken: null,
          backfillPageToken: page.nextPageToken,
          backfillStartToken: cur.backfillStartToken,
          pageProcessedIds: [],
          lastModifiedTime: nextMod,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gdrive",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          skipped,
          skippedNote,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
        cur = { ...cur, ...nextState };
        if (pagesDone >= MAX_PAGES_PER_STREAM_PER_RUN || !hasBudget(budget, 10)) {
          hasMore = true;
          break;
        }
      } else {
        const nextState = {
          changesPageToken: cur.backfillStartToken,
          backfillPageToken: null,
          backfillStartToken: null,
          pageProcessedIds: [],
          lastModifiedTime: nextMod,
        };
        budget.steps += 1;
        const cp = await job.call("checkpoint_stream", {
          revision,
          runId,
          stream: "gdrive",
          state: nextState,
          created: delivered.created,
          duplicates: delivered.duplicates,
          skipped,
          skippedNote,
          commit: delivered.commit,
        });
        if (cp?.stale) return { stale: true, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore: false };
        cur = { ...cur, ...nextState };
        break;
      }
    }

    return { stale: false, created: totalCreated, duplicates: totalDuplicates, skipped: totalSkipped, commit: lastCommit, hasMore };
  }

  // Ephemeral bounded sync job (triggered by cron every 15 minutes or manually).
  async sync(input, job) {
    const force = input?.force === true;
    const runId = Number(job.run ?? 0);
    const budget = { steps: 1, bytes: 0 };

    const lease = await job.call("begin_sync", { runId, force });
    if (!lease?.acquired) {
      return { skipped: true, reason: lease?.reason || "not_acquired", backoffUntil: lease?.backoffUntil ?? null };
    }

    const { revision, config, cursors, nextStream } = lease;
    const cursorsMeta = {
      accountEmail: cursors.accountEmail ?? null,
      rootFolderId: cursors.rootFolderId ?? null,
    };
    const streams = [];
    if (config.gmail) streams.push("gmail");
    if (config.gdrive) streams.push("gdrive");
    if (streams.length === 2 && Number(nextStream) % 2 === 1) {
      streams.reverse();
    }

    let created = 0;
    let duplicates = 0;
    let skipped = 0;
    let lastCommit = null;
    let hasMore = false;

    try {
      for (const stream of streams) {
        if (!hasBudget(budget, 12)) {
          hasMore = true;
          break;
        }
        const res = stream === "gmail"
          ? await this.#syncGmail(job, { revision, runId, config, state: cursors.gmail, cursorsMeta, budget })
          : await this.#syncDrive(job, { revision, runId, config, state: cursors.gdrive, cursorsMeta, budget });
        created += Number(res.created ?? 0);
        duplicates += Number(res.duplicates ?? 0);
        skipped += Number(res.skipped ?? 0);
        if (res.commit) lastCommit = res.commit;
        if (res.hasMore) hasMore = true;
        if (res.stale) {
          return { stale: true, created, duplicates, skipped, commit: lastCommit };
        }
      }

      await job.call("finish_sync", {
        revision,
        runId,
        hasMore,
        commit: lastCommit,
        nextStream: (Number(nextStream) + 1) % 2,
      });

      return {
        ok: true,
        created,
        duplicates,
        skipped,
        commit: lastCommit,
        hasMore,
      };
    } catch (err) {
      const msg = summarizeError(err);
      const backoffMs = detectRateLimitBackoffMs(err);
      await job.call("record_error", { revision, runId, error: msg, backoffMs });
      throw new Error(msg);
    }
  }
}
