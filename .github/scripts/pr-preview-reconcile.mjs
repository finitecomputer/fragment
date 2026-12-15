// Live-state reconciler for `.github/workflows/pr-preview.yml`.
//
// Level-triggered reconciliation guarantees:
// 1. Unrelated label add/remove events route out of `pr-preview-<N>` so they
//    never evict a pending deploy or teardown.
// 2. Any meaningful `pull_request` run (including a stale full rerun that
//    evicts a queued push) reconciles to the LIVE PR head SHA rather than the
//    stale trigger SHA, and skips if that live head is already deployed.
// 3. `deploy` and `teardown` each re-verify live PR state inside the mutating
//    job before touching Cloudflare so individual job retries ("Re-run failed
//    jobs") can never publish stale code or tear down a restored preview.

export const STICKY_MARKER = "<!-- fragment-pr-preview -->";
export const TEARING_DOWN_HEADING = "### Branch Preview Tearing Down";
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

function shaMatchesShort(fullSha, shortSha) {
  if (!fullSha || !shortSha) return false;
  const full = fullSha.toLowerCase();
  const short = shortSha.toLowerCase();
  return full.startsWith(short) || short.startsWith(full);
}

/**
 * Decide the serialized preview action from live GitHub PR state.
 *
 * On `pull_request`, reconciles to the LIVE PR head (`pr.headSha`) so a stale
 * full rerun that evicts a queued push still converges the preview to the
 * newest head instead of dropping it, and skips when that head is already live.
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
    // was restored before a queued teardown ran, leave the preview intact.
    if (eventName !== "pull_request") {
      return { action: "noop", deploySha: "", reason: "preview label is currently active on open PR" };
    }
    const liveSha = String(pr.headSha || "").trim().toLowerCase();
    if (!FULL_SHA_RE.test(liveSha)) {
      return { action: "noop", deploySha: "", reason: "missing or invalid live commit SHA" };
    }
    const deployedShort = deployedShaFromComment(stickyCommentBody);
    if (deployedShort && shaMatchesShort(liveSha, deployedShort)) {
      return {
        action: "noop",
        deploySha: "",
        reason: "live PR head is already deployed and ready",
      };
    }
    return {
      action: "deploy",
      deploySha: liveSha,
      reason: "open same-repo PR has preview label and needs deploy at live head",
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

/**
 * Re-validate inside the `deploy` job right before building or publishing so
 * an individual job retry ("Re-run failed jobs") or a push/unlabel that landed
 * mid-build can never publish a stale commit or overwrite a newer preview.
 */
export function reverifyDeployTarget({
  deploySha,
  repository,
  pr,
  stickyCommentBody = null,
}) {
  const targetSha = String(deploySha || "").trim().toLowerCase();
  if (!FULL_SHA_RE.test(targetSha)) {
    return { proceed: false, reason: "invalid deploy SHA" };
  }
  if (!pr || !validPrNumber(pr.number)) {
    return { proceed: false, reason: "missing or invalid pull request" };
  }
  if (!repository || pr.headRepoFullName !== repository) {
    return { proceed: false, reason: "fork or unknown head repository" };
  }
  const labels = Array.isArray(pr.labels) ? pr.labels : [];
  if (pr.state !== "open" || !labels.includes(PREVIEW_LABEL)) {
    return { proceed: false, reason: "PR is no longer open with the preview label" };
  }
  const liveSha = String(pr.headSha || "").trim().toLowerCase();
  if (liveSha !== targetSha) {
    return { proceed: false, reason: "checked-out deploy SHA is no longer the live PR head" };
  }
  const deployedShort = deployedShaFromComment(stickyCommentBody);
  if (deployedShort && shaMatchesShort(targetSha, deployedShort)) {
    return { proceed: false, reason: "live PR head is already deployed and ready" };
  }
  return { proceed: true, reason: "live PR head still matches deploy SHA" };
}

/**
 * Re-validate inside the `teardown` job right before deleting resources so an
 * individual retry of a failed teardown after the `preview` label was restored
 * cannot delete a fresh preview. Always preserves explicit `workflow_dispatch`.
 */
export function reverifyTeardownTarget({
  eventName,
  eventAction = "",
  eventLabel = "",
  repository,
  pr,
  stickyCommentBody = null,
}) {
  if (eventName === "workflow_dispatch") {
    if (!validPrNumber(pr?.number)) {
      return { proceed: false, reason: "invalid pull request number" };
    }
    return { proceed: true, reason: "explicit manual teardown requested" };
  }
  const res = decidePreviewAction({
    eventName,
    eventAction,
    eventLabel,
    repository,
    pr,
    stickyCommentBody,
  });
  return {
    proceed: res.action === "teardown",
    reason: res.reason,
  };
}
