import assert from "node:assert/strict";
import test from "node:test";
import { jobProgressPercent } from "../src/utils/jobProgress.ts";

const progress = { totalBytesTotal: 0, totalBytesCopied: 0, completedFiles: 1, totalFiles: 4 };

test("a single transfer uses bytes, including a measured zero", () => {
  const copy = { ...progress, completedFiles: 0, totalFiles: 1, totalBytesTotal: 100, overallPercent: 37 };
  assert.equal(jobProgressPercent(copy), 0);
  assert.equal(jobProgressPercent({ ...copy, totalBytesCopied: 68 }), 68);
});

test("explicit progress takes precedence over file counts when byte totals are unknown", () => {
  assert.equal(jobProgressPercent({ ...progress, overallPercent: 0 }), 0);
  assert.equal(jobProgressPercent({ ...progress, overallPercent: 37 }), 37);
  assert.equal(jobProgressPercent(progress), 25);
});

test("percentages round and stay within the progress bar bounds", () => {
  assert.equal(jobProgressPercent({ ...progress, totalFiles: 6 }), 17);
  assert.equal(jobProgressPercent({ ...progress, completedFiles: 5 }), 100);
  assert.equal(jobProgressPercent({ ...progress, overallPercent: -1 }), 0);
});

test("missing totals and non-finite measurements stay indeterminate", () => {
  assert.equal(jobProgressPercent(), undefined);
  assert.equal(jobProgressPercent({ ...progress, totalFiles: 0 }), undefined);
  assert.equal(jobProgressPercent({ ...progress, overallPercent: NaN }), undefined);
  assert.equal(jobProgressPercent({ ...progress, totalBytesTotal: 1, totalBytesCopied: Infinity }), undefined);
});
