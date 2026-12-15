// Live-state reconciler for `.github/workflows/pr-preview.yml`.
//
// GitHub's `concurrency` group holds at most one running and one pending run:
// 1. Unrelated label add/remove events are routed out of `pr-preview-<N>` so
//    they can never evict a pending deploy or teardown.
// 2. Meaningful events enter `pr-preview-<N>` and decide deploy vs. teardown
//    from live PR state + the bot's sticky comment, so a `synchronize` or
//    `closed` event that evicts a pending `unlabeled` still tears down.
// 3. `deploy` only runs on `pull_request` when the triggering head SHA still
//    matches the live PR head, binding checkout and the advertised SHA to the
//    exact same commit and preventing stale reruns from replacing newer code.

export const STICKY_MARKER = "<!-- fragment-pr-preview -->";
export const TORN_DOWN_HEADING = "### Branch Preview Torn Down";
export const PREVIEW_LABEL = "preview";
export const BOT_LOGIN = "github-actions[bot]";

const PR_NUMBER_RE = /^[1-9][0-9]{0,5}$/;
const FULL_SHA_RE = /^[a-f0-9]{40}$/i;
const SHORT_SHA_RE = /- \*\*Commit:\*\* `([a-f0-9]{7,40})`/i;

export function validPrNumber(value) {
  return PR_NUMBER_RE.test(String(value ?? "").trim());
}

export function isIgnoredLabelEvent(eventName, eventAction, eventLabel) {
  return (
    (eventName === "pull_request_target" &&
      eventAction === "unlabeled" &&
      eventLabel !== PREVIEW_LABEL) ||
    (eventName === "pull_request" &&
      eventAction === "labeled" &&
      eventLabel !== PREVIEW_LABEL)
  );
}

/**
 * Mirrors the workflow-level `concurrency.group` expression in
 * `.github/workflows/pr-preview.yml`.
 */
export function concurrencyGroupForEvent({
  eventName,
  eventAction = "",
  eventLabel = "",
  prNumber,
  runId,
}) {
  if (isIgnoredLabelEvent(eventName, eventAction, eventLabel)) {
    return `pr-preview-ignore-${runId}`;
  }
  return `pr-preview-${prNumber}`;
}

export function findStickyPreviewComment(comments) {
  if (!Array.isArray(comments)) return null;
  return (
    comments.find(
      (c) =>
        c &&
        c.user?.login === BOT_LOGIN &&
        typeof c.body === "string" &&
        c.body.includes(STICKY_MARKER),
    ) ?? null
  );
}

export function hasActivePreviewComment(commentBody) {
  return Boolean(
    typeof commentBody === "string" &&
      commentBody.includes(STICKY_MARKER) &&
      !commentBody.includes(TORN_DOWN_HEADING),
  );
}

export function deployedShaFromComment(commentBody) {
  if (!hasActivePreviewComment(commentBody)) return null;
  if (!commentBody.includes("### Branch Preview Ready")) return null;
  return SHORT_SHA_RE.exec(commentBody)?.[1]?.toLowerCase() ?? null;
}

/**
 * Decide the serialized preview action from live GitHub PR state.
 *
 * @param {object} input
 * @param {string} input.eventName - "pull_request" | "pull_request_target" | "workflow_dispatch"
 * @param {string} [input.eventAction] - webhook action ("labeled", "unlabeled", "synchronize", "reopened", "closed")
 * @param {string} [input.eventLabel] - label name for labeled/unlabeled events
 * @param {string} [input.eventHeadSha] - triggering `github.event.pull_request.head.sha`
 * @param {string} input.repository - "owner/repo"
 * @param {object|null} input.pr - live PR snapshot `{ number, state, headRepoFullName, headSha, labels }`
 * @param {string|null} [input.stickyCommentBody] - live bot-authored sticky comment body if present
 * @returns {{ action: "deploy" | "teardown" | "noop", deploySha: string, reason: string }}
 */
export function decidePreviewAction({
  eventName,
  eventAction = "",
  eventLabel = "",
  eventHeadSha = "",
  repository,
  pr,
  stickyCommentBody = null,
}) {
  if (eventName === "workflow_dispatch") {
    if (!validPrNumber(pr?.number)) {
      return { action: "noop", deploySha: "", reason: "invalid pull request number" };
    }
    return { action: "teardown", deploySha: "", reason: "manual teardown requested" };
  }

  if (isIgnoredLabelEvent(eventName, eventAction, eventLabel)) {
    return { action: "noop", deploySha: "", reason: "unrelated label event" };
  }

  if (!pr || !validPrNumber(pr.number)) {
    return { action: "noop", deploySha: "", reason: "missing or invalid pull request" };
  }

  // Fork PRs never deploy or enter the pr-preview environment.
  if (!repository || pr.headRepoFullName !== repository) {
    return { action: "noop", deploySha: "", reason: "fork or unknown head repository" };
  }

  const labels = Array.isArray(pr.labels) ? pr.labels : [];
  const hasLabel = labels.includes(PREVIEW_LABEL);
  const isOpen = pr.state === "open";
  const shouldExist = isOpen && hasLabel;
  const activeComment = hasActivePreviewComment(stickyCommentBody);
  const explicitTeardown =
    (eventAction === "unlabeled" && eventLabel === PREVIEW_LABEL) ||
    eventAction === "closed";

  if (shouldExist) {
    // `pull_request_target` never runs PR code or deploys; if the preview label
    // was re-added before a queued teardown ran, leave the preview intact.
    if (eventName !== "pull_request") {
      return { action: "noop", deploySha: "", reason: "preview label is currently active on open PR" };
    }
    const triggerSha = String(eventHeadSha || "").trim().toLowerCase();
    const liveSha = String(pr.headSha || "").trim().toLowerCase();
    if (!FULL_SHA_RE.test(triggerSha) || !FULL_SHA_RE.test(liveSha)) {
      return { action: "noop", deploySha: "", reason: "missing or invalid commit SHA" };
    }
    if (triggerSha !== liveSha) {
      return {
        action: "noop",
        deploySha: "",
        reason: "stale triggering head SHA does not match live PR head",
      };
    }
    return {
      action: "deploy",
      deploySha: triggerSha,
      reason: "open same-repo PR has preview label at current head",
    };
  }

  // PR is closed or no longer has `preview`: tear down whenever a preview is
  // active (even if a later `synchronize` event replaced a pending `unlabeled`
  // run) or when explicitly triggered by unlabel/close.
  if (activeComment || explicitTeardown) {
    return {
      action: "teardown",
      deploySha: "",
      reason: activeComment
        ? "reconciling active preview whose PR is closed or unlabeled"
        : "explicit unlabel or close teardown",
    };
  }

  return { action: "noop", deploySha: "", reason: "no active preview to tear down" };
}
