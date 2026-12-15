// Live-state reconciler for `.github/workflows/pr-preview.yml`.
//
// GitHub's `concurrency` group holds at most one running and one pending run:
// if `unlabeled` is queued behind a running deploy and a later `synchronize`
// or `closed` event arrives, GitHub replaces the pending `unlabeled` run.
// Deciding deploy vs. teardown from live PR state + sticky comment state
// inside the serialized run guarantees teardown is never dropped, and lets
// `pull_request_target` tear down conflicted PRs without ever executing PR
// code with deployment credentials.

export const STICKY_MARKER = "<!-- fragment-pr-preview -->";
export const TORN_DOWN_HEADING = "### Branch Preview Torn Down";
export const PREVIEW_LABEL = "preview";

const PR_NUMBER_RE = /^[1-9][0-9]{0,5}$/;
const SHORT_SHA_RE = /- \*\*Commit:\*\* `([a-f0-9]{7,40})`/i;

export function validPrNumber(value) {
  return PR_NUMBER_RE.test(String(value ?? "").trim());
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
 * @param {string} input.repository - "owner/repo"
 * @param {object|null} input.pr - live PR snapshot `{ number, state, headRepoFullName, headSha, labels }`
 * @param {string|null} [input.stickyCommentBody] - live sticky comment body if present
 * @returns {{ action: "deploy" | "teardown" | "noop", reason: string }}
 */
export function decidePreviewAction({
  eventName,
  eventAction = "",
  eventLabel = "",
  repository,
  pr,
  stickyCommentBody = null,
}) {
  if (eventName === "workflow_dispatch") {
    if (!validPrNumber(pr?.number)) {
      return { action: "noop", reason: "invalid pull request number" };
    }
    return { action: "teardown", reason: "manual teardown requested" };
  }

  if (!pr || !validPrNumber(pr.number)) {
    return { action: "noop", reason: "missing or invalid pull request" };
  }

  // Fork PRs never deploy or enter the pr-preview environment.
  if (!repository || pr.headRepoFullName !== repository) {
    return { action: "noop", reason: "fork or unknown head repository" };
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
      return { action: "noop", reason: "preview label is currently active on open PR" };
    }
    if (eventAction === "labeled" && eventLabel && eventLabel !== PREVIEW_LABEL) {
      const deployedSha = deployedShaFromComment(stickyCommentBody);
      const headShort = typeof pr.headSha === "string" ? pr.headSha.slice(0, 12).toLowerCase() : "";
      if (deployedSha && headShort && (deployedSha.startsWith(headShort) || headShort.startsWith(deployedSha))) {
        return { action: "noop", reason: "unrelated label on already-current preview" };
      }
    }
    return { action: "deploy", reason: "open same-repo PR has preview label" };
  }

  // PR is closed or no longer has `preview`: tear down whenever a preview is
  // active (even if a later `synchronize` or `labeled` event replaced the
  // pending `unlabeled` run) or when explicitly triggered by unlabel/close.
  if (activeComment || explicitTeardown) {
    return {
      action: "teardown",
      reason: activeComment
        ? "reconciling active preview whose PR is closed or unlabeled"
        : "explicit unlabel or close teardown",
    };
  }

  return { action: "noop", reason: "no active preview to tear down" };
}
