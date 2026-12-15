import assert from "node:assert/strict";
import { test } from "node:test";
import {
  STICKY_MARKER,
  TORN_DOWN_HEADING,
  decidePreviewAction,
  deployedShaFromComment,
  hasActivePreviewComment,
  validPrNumber,
} from "./pr-preview-reconcile.mjs";

const REPO = "finitecomputer/fragment";
const READY_COMMENT = `${STICKY_MARKER}\n### Branch Preview Ready\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`015e9edfe156\`\n`;
const DEPLOYING_COMMENT = `${STICKY_MARKER}\n### Branch Preview Deploying\n\n- **URL:** https://pr-1894.finite.build\n- **Commit:** \`015e9edfe156\`\n`;
const TORN_DOWN_COMMENT = `${STICKY_MARKER}\n${TORN_DOWN_HEADING}\n\n- **Branch:** \`pr-1894\`\n`;

const pr = (overrides = {}) => ({
  number: 1894,
  state: "open",
  headRepoFullName: REPO,
  headSha: "015e9edfe1561b24621e6a0945fdefab4378e30b",
  labels: ["preview"],
  ...overrides,
});

test("validPrNumber matches xtask pr_branch rules", () => {
  for (const good of [1, "42", "1894", "999999"]) assert.equal(validPrNumber(good), true);
  for (const bad of ["", "0", "01894", "1234567", "pr-1894", "-1", null]) assert.equal(validPrNumber(bad), false);
});

test("comment helpers distinguish active ready/deploying comments from torn down", () => {
  assert.equal(hasActivePreviewComment(READY_COMMENT), true);
  assert.equal(hasActivePreviewComment(DEPLOYING_COMMENT), true);
  assert.equal(hasActivePreviewComment(TORN_DOWN_COMMENT), false);
  assert.equal(hasActivePreviewComment(null), false);
  assert.equal(deployedShaFromComment(READY_COMMENT), "015e9edfe156");
  assert.equal(deployedShaFromComment(DEPLOYING_COMMENT), null);
  assert.equal(deployedShaFromComment(TORN_DOWN_COMMENT), null);
});

test("open same-repo PR with preview label deploys on pull_request", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "preview",
    repository: REPO,
    pr: pr(),
    stickyCommentBody: null,
  });
  assert.equal(res.action, "deploy");
});

test("concurrency race: unlabel mid-deploy followed by push (synchronize) still tears down", () => {
  // Pending `unlabeled` run was evicted by `synchronize` on the now-unlabeled PR.
  // Live PR has no `preview` label while the sticky comment is still active.
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "synchronize",
    repository: REPO,
    pr: pr({ labels: [] }),
    stickyCommentBody: READY_COMMENT,
  });
  assert.equal(res.action, "teardown");
});

test("concurrency race: unlabel mid-deploy followed by unrelated label still tears down", () => {
  const res = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "needs-review",
    repository: REPO,
    pr: pr({ labels: ["needs-review"] }),
    stickyCommentBody: DEPLOYING_COMMENT,
  });
  assert.equal(res.action, "teardown");
});

test("concurrency race: unlabel mid-deploy followed by close still tears down", () => {
  const res = decidePreviewAction({
    eventName: "pull_request_target",
    eventAction: "closed",
    repository: REPO,
    pr: pr({ state: "closed", labels: [] }),
    stickyCommentBody: READY_COMMENT,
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
    stickyCommentBody: READY_COMMENT,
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
    stickyCommentBody: READY_COMMENT,
  });
  assert.equal(res.action, "noop");
});

test("unrelated label on already-current preview is a noop, but stale SHA deploys", () => {
  const current = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "bug",
    repository: REPO,
    pr: pr({ labels: ["preview", "bug"] }),
    stickyCommentBody: READY_COMMENT,
  });
  assert.equal(current.action, "noop");

  const stale = decidePreviewAction({
    eventName: "pull_request",
    eventAction: "labeled",
    eventLabel: "bug",
    repository: REPO,
    pr: pr({ labels: ["preview", "bug"], headSha: "deadbeef1234567890abcdef" }),
    stickyCommentBody: READY_COMMENT,
  });
  assert.equal(stale.action, "deploy");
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
      stickyCommentBody: READY_COMMENT,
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
