import assert from "node:assert/strict";
import { test } from "node:test";
import {
  BOT_LOGIN,
  STICKY_MARKER,
  TEARING_DOWN_HEADING,
  TORN_DOWN_HEADING,
  concurrencyGroupForEvent,
  decidePreviewAction,
  deployedShaFromComment,
  findStickyPreviewComment,
  hasActivePreviewComment,
  reverifyDeployTarget,
  reverifyTeardownTarget,
  validPrNumber,
} from "./pr-preview-reconcile.mjs";

const REPO = "finitecomputer/fragment";
const SHA_A = "015e9edfe1561b24621e6a0945fdefab4378e30b";
const SHA_B = "2747a8cfce2e8d8b3fe9db88f10284c5072c4940";
const READY_COMMENT_A = `${STICKY_MARKER}\n### Branch Preview Ready\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`${SHA_A.slice(0, 12)}\`\n`;
const READY_COMMENT_B = `${STICKY_MARKER}\n### Branch Preview Ready\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`${SHA_B.slice(0, 12)}\`\n`;
const DEPLOYING_COMMENT_A = `${STICKY_MARKER}\n### Branch Preview Deploying\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`${SHA_A.slice(0, 12)}\`\n`;
const TEARING_DOWN_COMMENT = `${STICKY_MARKER}\n${TEARING_DOWN_HEADING}\n\n- **Branch:** \`pr-1894\`\n`;
const TORN_DOWN_COMMENT = `${STICKY_MARKER}\n${TORN_DOWN_HEADING}\n\n- **Branch:** \`pr-1894\`\n`;

const pr = (overrides = {}) => ({
  number: 1894,
  state: "open",
  headRepoFullName: REPO,
  headSha: SHA_A,
  labels: ["preview"],
  ...overrides,
});

// Minimal model of GitHub Actions `concurrency: { group, cancel-in-progress: false, queue: max }`:
// each group runs one active entry and keeps a FIFO queue of pending entries
// (up to 100) so later arrivals never evict earlier pending work.
function enqueueFifo(groups, item) {
  const g = groups.get(item.group) ?? { running: null, queue: [] };
  if (!g.running) g.running = item;
  else g.queue.push(item);
  groups.set(item.group, g);
}

// Single-pending-slot model for testing unrelated-label group isolation.
function enqueue(groups, item) {
  const g = groups.get(item.group) ?? { running: null, pending: null };
  if (!g.running) g.running = item;
  else g.pending = item;
  groups.set(item.group, g);
}

test("validPrNumber matches xtask pr_branch rules", () => {
  for (const good of [1, "42", "1894", "999999"]) assert.equal(validPrNumber(good), true);
  for (const bad of ["", "0", "01894", "1234567", "pr-1894", "-1", null]) assert.equal(validPrNumber(bad), false);
});

test("findStickyPreviewComment requires github-actions[bot] authorship", () => {
  const spoofed = { id: 1, user: { login: "someone-else" }, body: READY_COMMENT_A };
  const real = { id: 2, user: { login: BOT_LOGIN }, body: READY_COMMENT_A };
  assert.equal(findStickyPreviewComment([spoofed]), null);
  assert.equal(findStickyPreviewComment([spoofed, real])?.id, 2);
});

test("comment helpers distinguish active ready/deploying/tearing-down comments from torn down", () => {
  assert.equal(hasActivePreviewComment(READY_COMMENT_A), true);
  assert.equal(hasActivePreviewComment(DEPLOYING_COMMENT_A), true);
  assert.equal(hasActivePreviewComment(TEARING_DOWN_COMMENT), true);
  assert.equal(hasActivePreviewComment(TORN_DOWN_COMMENT), false);
  assert.equal(hasActivePreviewComment(null), false);
  assert.equal(deployedShaFromComment(READY_COMMENT_A), SHA_A.slice(0, 12));
  assert.equal(deployedShaFromComment(DEPLOYING_COMMENT_A), null);
  assert.equal(deployedShaFromComment(TEARING_DOWN_COMMENT), null);
  assert.equal(deployedShaFromComment(TORN_DOWN_COMMENT), null);
});

test("partial teardown or failed final comment update followed by relabel at same SHA redeploys", () => {
  // Teardown marks `Branch Preview Tearing Down` before deleting resources,
  // invalidating `Branch Preview Ready` even if deletion fails partway or the
  // final `Torn Down` comment update fails.
  const relabeled = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ headSha: SHA_A, labels: ["preview"] }),
    stickyCommentBody: TEARING_DOWN_COMMENT,
  });
  assert.equal(relabeled.action, "deploy");
  assert.equal(relabeled.deploySha, SHA_A);

  const reverify = reverifyDeployTarget({
    deploySha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_A, labels: ["preview"] }),
    stickyCommentBody: TEARING_DOWN_COMMENT,
  });
  assert.equal(reverify.proceed, true);

  // If the PR stays unlabeled after a partial teardown, the active
  // Tearing Down marker still triggers cleanup on subsequent reconciliation.
  const finishTeardown = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_A, labels: [] }),
    stickyCommentBody: TEARING_DOWN_COMMENT,
  });
  assert.equal(finishTeardown.action, "teardown");
});

test("FIFO queue: cleanup rerun behind queued push B does not evict B, and stays trusted cleanup only", () => {
  const groups = new Map();
  const deployA = {
    id: "deploy-A",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "labeled",
      eventLabel: "preview",
      prNumber: 1894,
      runId: 300,
    }),
  };
  const pushB = {
    id: "push-B",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "synchronize",
      prNumber: 1894,
      runId: 301,
    }),
  };
  const cleanupRerun = {
    id: "target-unlabel-rerun",
    group: concurrencyGroupForEvent({
      eventName: "pull_request_target",
      eventAction: "unlabeled",
      eventLabel: "preview",
      prNumber: 1894,
      runId: 299,
    }),
  };

  enqueueFifo(groups, deployA);
  enqueueFifo(groups, pushB);
  enqueueFifo(groups, cleanupRerun);

  // With `queue: max`, both pushB and cleanupRerun stay queued in FIFO order.
  assert.deepEqual(
    groups.get("pr-preview-1894").queue.map((x) => x.id),
    ["push-B", "target-unlabel-rerun"],
  );

  // 1) pushB runs next and deploys live head B.
  const decisionB = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: ["preview"] }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(decisionB.action, "deploy");
  assert.equal(decisionB.deploySha, SHA_B);

  // 2) cleanupRerun runs after B, sees preview is active, and no-ops without deploying.
  const decisionCleanup = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: ["preview"] }),
    stickyCommentBody: READY_COMMENT_B,
  });
  assert.equal(decisionCleanup.action, "noop");
});

test("open same-repo PR with preview label deploys at exact live head SHA", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ headSha: SHA_A }),
    stickyCommentBody: null,
  });
  assert.equal(res.action, "deploy");
  assert.equal(res.deploySha, SHA_A);
});

test("stale full rerun arriving behind a pending current push still deploys the live head B", () => {
  const groups = new Map();
  const running = {
    id: "deploy-earlier",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "labeled",
      eventLabel: "preview",
      prNumber: 1894,
      runId: 200,
    }),
  };
  const pushB = {
    id: "push-B",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "synchronize",
      prNumber: 1894,
      runId: 201,
    }),
  };
  const rerunA = {
    id: "full-rerun-A",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "synchronize",
      prNumber: 1894,
      runId: 199,
    }),
  };

  enqueue(groups, running);
  enqueue(groups, pushB);
  enqueue(groups, rerunA); // replaces pending pushB in pr-preview-1894
  assert.equal(groups.get("pr-preview-1894").pending.id, "full-rerun-A");

  // When rerunA runs reconcile after running finishes, it reconciles to live
  // head B (which is not yet deployed), so B is deployed instead of lost.
  const decision = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(decision.action, "deploy");
  assert.equal(decision.deploySha, SHA_B);
});

test("stale full rerun after live head B is already ready returns noop (never overwrites B)", () => {
  const decision = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_B,
  });
  assert.equal(decision.action, "noop");
  assert.equal(decision.deploySha, "");
});

test("individual deploy retry after newer B deployed refuses to overwrite B with stale A", () => {
  // Simulates clicking "Re-run failed jobs" on A's failed deploy job where
  // GitHub retains the stale `needs.reconcile.outputs.deploy_sha = SHA_A`.
  const staleRetry = reverifyDeployTarget({
    deploySha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_B,
  });
  assert.equal(staleRetry.proceed, false);

  // Also refuses if the preview label was removed or PR closed before retry.
  const unlabeledRetry = reverifyDeployTarget({
    deploySha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_A, labels: [] }),
    stickyCommentBody: DEPLOYING_COMMENT_A,
  });
  assert.equal(unlabeledRetry.proceed, false);

  // Still proceeds if live head is still A and A failed while deploying.
  const validRetry = reverifyDeployTarget({
    deploySha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_A }),
    stickyCommentBody: DEPLOYING_COMMENT_A,
  });
  assert.equal(validRetry.proceed, true);
});

test("individual teardown retry after preview label restored refuses to delete fresh preview", () => {
  // Simulates clicking "Re-run failed jobs" on a failed teardown job after the
  // preview label was restored on the open PR (retaining stale reconcile=teardown).
  const restored = reverifyTeardownTarget({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: ["preview"] }),
    stickyCommentBody: READY_COMMENT_B,
  });
  assert.equal(restored.proceed, false);

  // Still proceeds if the PR is still unlabeled/closed.
  const stillUnlabeled = reverifyTeardownTarget({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: [] }),
    stickyCommentBody: READY_COMMENT_B,
  });
  assert.equal(stillUnlabeled.proceed, true);

  // Always preserves explicit manual workflow_dispatch teardown.
  const manual = reverifyTeardownTarget({
    eventName: "workflow_dispatch",
    repository: REPO,
    pr: { number: 1894 },
  });
  assert.equal(manual.proceed, true);
});

test("unrelated-unlabel sequence: removing needs-review while A deploys and B is queued does not evict B", () => {
  const groups = new Map();
  const runA = {
    id: "deploy-A",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "labeled",
      eventLabel: "preview",
      prNumber: 1894,
      runId: 100,
    }),
  };
  const runB = {
    id: "push-B",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "synchronize",
      prNumber: 1894,
      runId: 101,
    }),
  };
  const unrelatedUnlabel = {
    id: "unlabel-needs-review",
    group: concurrencyGroupForEvent({
      eventName: "pull_request_target",
      eventAction: "unlabeled",
      eventLabel: "needs-review",
      prNumber: 1894,
      runId: 102,
    }),
  };
  const unrelatedLabel = {
    id: "label-bug",
    group: concurrencyGroupForEvent({
      eventName: "pull_request",
      eventAction: "labeled",
      eventLabel: "bug",
      prNumber: 1894,
      runId: 103,
    }),
  };

  enqueue(groups, runA);
  enqueue(groups, runB);
  enqueue(groups, unrelatedUnlabel);
  enqueue(groups, unrelatedLabel);

  assert.equal(groups.get("pr-preview-1894").running.id, "deploy-A");
  assert.equal(groups.get("pr-preview-1894").pending.id, "push-B");
  assert.notEqual(unrelatedUnlabel.group, "pr-preview-1894");
  assert.notEqual(unrelatedLabel.group, "pr-preview-1894");

  const decisionB = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(decisionB.action, "deploy");
  assert.equal(decisionB.deploySha, SHA_B);
});

test("concurrency race: unlabel preview mid-deploy followed by push or close still tears down", () => {
  const pushAfterUnlabel = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: [] }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(pushAfterUnlabel.action, "teardown");

  const closeAfterUnlabel = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "closed",
    repository: REPO,
    pr: pr({ state: "closed", labels: [] }),
    stickyCommentBody: DEPLOYING_COMMENT_A,
  });
  assert.equal(closeAfterUnlabel.action, "teardown");
});

test("conflicted PR unlabeled or closed via pull_request_target tears down without PR code", () => {
  const unlabeled = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ labels: [] }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(unlabeled.action, "teardown");

  const partial = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ labels: [] }),
    stickyCommentBody: null,
  });
  assert.equal(partial.action, "teardown");
});

test("unlabeled then quickly re-labeled skips queued pull_request_target teardown", () => {
  const res = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "unlabeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr({ labels: ["preview"] }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(res.action, "noop");
});

test("ordinary synchronize on never-previewed or already-torn-down PR is a noop", () => {
  for (const comment of [null, TORN_DOWN_COMMENT]) {
    const res = decidePreviewAction({
      eventName: "pull_request",
      eventAction: "synchronize",
      repository: REPO,
      pr: pr({ labels: [] }),
      stickyCommentBody: comment,
    });
    assert.equal(res.action, "noop");
  }
});

test("fork PRs are always refused on both pull_request and pull_request_target", () => {
  for (const eventName of ["pull_request", "pull_request_target"]) {
    const res = decidePreviewAction({
      eventName,
      eventAction: eventName === "pull_request" ? "labeled" : "unlabeled",
      eventLabel: "preview",
      repository: REPO,
      pr: pr({ headRepoFullName: "attacker/fragment" }),
      stickyCommentBody: READY_COMMENT_A,
    });
    assert.equal(res.action, "noop");
  }
});

test("workflow_dispatch always triggers teardown for valid PR numbers", () => {
  assert.equal(
    decidePreviewAction({
      eventName: "workflow_dispatch",
      repository: REPO,
      pr: { number: 1894 },
    }).action,
    "teardown",
  );
  assert.equal(
    decidePreviewAction({
      eventName: "workflow_dispatch",
      repository: REPO,
      pr: { number: "0" },
    }).action,
    "noop",
  );
});
