import assert from "node:assert/strict";
import { test } from "node:test";
import {
  BOT_LOGIN,
  STICKY_MARKER,
  TORN_DOWN_HEADING,
  concurrencyGroupForEvent,
  decidePreviewAction,
  deployedShaFromComment,
  findStickyPreviewComment,
  hasActivePreviewComment,
  validPrNumber,
} from "./pr-preview-reconcile.mjs";

const REPO = "finitecomputer/fragment";
const SHA_A = "015e9edfe1561b24621e6a0945fdefab4378e30b";
const SHA_B = "2747a8cfce2e8d8b3fe9db88f10284c5072c4940";
const READY_COMMENT_A = `${STICKY_MARKER}\n### Branch Preview Ready\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`${SHA_A.slice(0, 12)}\`\n`;
const DEPLOYING_COMMENT_A = `${STICKY_MARKER}\n### Branch Preview Deploying\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`${SHA_A.slice(0, 12)}\`\n`;
const TORN_DOWN_COMMENT = `${STICKY_MARKER}\n${TORN_DOWN_HEADING}\n\n- **Branch:** \`pr-1894\`\n`;

const pr = (overrides = {}) => ({
  number: 1894,
  state: "open",
  headRepoFullName: REPO,
  headSha: SHA_A,
  labels: ["preview"],
  ...overrides,
});

// Minimal model of GitHub Actions `concurrency: { group, cancel-in-progress: false }`:
// each group holds at most one running and one pending entry; a new arrival in
// the same group replaces only the pending entry.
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

test("comment helpers distinguish active ready/deploying comments from torn down", () => {
  assert.equal(hasActivePreviewComment(READY_COMMENT_A), true);
  assert.equal(hasActivePreviewComment(DEPLOYING_COMMENT_A), true);
  assert.equal(hasActivePreviewComment(TORN_DOWN_COMMENT), false);
  assert.equal(hasActivePreviewComment(null), false);
  assert.equal(deployedShaFromComment(READY_COMMENT_A), SHA_A.slice(0, 12));
  assert.equal(deployedShaFromComment(DEPLOYING_COMMENT_A), null);
  assert.equal(deployedShaFromComment(TORN_DOWN_COMMENT), null);
});

test("open same-repo PR with preview label deploys at exact matching SHA", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "preview",
    eventHeadSha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_A }),
    stickyCommentBody: null,
  });
  assert.equal(res.action, "deploy");
  assert.equal(res.deploySha, SHA_A);
});

test("stale event reconciled against a newer head returns noop instead of deploying stale code", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    eventHeadSha: SHA_A,
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(res.action, "noop");
  assert.equal(res.deploySha, "");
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

  // Neither unrelated label event touched `pr-preview-1894`, so push B remains pending.
  assert.equal(groups.get("pr-preview-1894").running.id, "deploy-A");
  assert.equal(groups.get("pr-preview-1894").pending.id, "push-B");
  assert.notEqual(unrelatedUnlabel.group, "pr-preview-1894");
  assert.notEqual(unrelatedLabel.group, "pr-preview-1894");

  // Once A finishes, pending B reconciles against live head B and deploys B.
  const decisionB = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    eventHeadSha: SHA_B,
    repository: REPO,
    pr: pr({ headSha: SHA_B }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(decisionB.action, "deploy");
  assert.equal(decisionB.deploySha, SHA_B);

  // Meanwhile the ignored label events are no-ops.
  assert.equal(
    decidePreviewAction({
      eventName: "pull_request_target",
      eventAction: "unlabeled",
      eventLabel: "needs-review",
      repository: REPO,
      pr: pr({ headSha: SHA_B }),
      stickyCommentBody: READY_COMMENT_A,
    }).action,
    "noop",
  );
});

test("concurrency race: unlabel preview mid-deploy followed by push (synchronize) still tears down", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    eventHeadSha: SHA_B,
    repository: REPO,
    pr: pr({ headSha: SHA_B, labels: [] }),
    stickyCommentBody: READY_COMMENT_A,
  });
  assert.equal(res.action, "teardown");
});

test("concurrency race: unlabel preview mid-deploy followed by close still tears down", () => {
  const res = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "closed",
    repository: REPO,
    pr: pr({ state: "closed", labels: [] }),
    stickyCommentBody: DEPLOYING_COMMENT_A,
  });
  assert.equal(res.action, "teardown");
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

  // Even if deploy failed before posting a comment, explicit unlabel still tears down.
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
      eventHeadSha: SHA_A,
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
      eventHeadSha: SHA_A,
      repository: REPO,
      pr: pr({ headRepoFullName: "attacker/fragment" }),
      stickyCommentBody: READY_COMMENT_A,
    });
    assert.equal(res.action, "noop");
  }
});

test("workflow_dispatch always triggers teardown for valid PR numbers", () => {
  const ok = decidePreviewAction({
    eventName: "workflow_dispatch",
    repository: REPO,
    pr: { number: 1894 },
  });
  assert.equal(ok.action, "teardown");

  const bad = decidePreviewAction({
    eventName: "workflow_dispatch",
    repository: REPO,
    pr: { number: "0" },
  });
  assert.equal(bad.action, "noop");
});
