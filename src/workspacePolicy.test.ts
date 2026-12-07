import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { decideExternalEdit } from "./saveConflict.ts";
import { rememberWorkspace, workspaceLabel } from "./workspaces.ts";

describe("decideExternalEdit", () => {
  it("ignores echoes of the editor, the loaded text, and the last write", () => {
    assert.equal(decideExternalEdit("a", "a", "a", "a"), "ignore");
    assert.equal(decideExternalEdit("a-edit", "a", "a", "a"), "ignore");
    assert.equal(decideExternalEdit("b", "a", "b", "b"), "ignore");
    assert.equal(decideExternalEdit("ABC", "A", "AB", "AB"), "ignore");
  });

  it("reloads a clean note and asks when local edits diverge", () => {
    assert.equal(decideExternalEdit("a", "a", "a", "b"), "reload");
    assert.equal(decideExternalEdit("a-edit", "a", "a", "b"), "ask");
  });
});

describe("rememberWorkspace", () => {
  it("keeps the newest path first and drops duplicates past the limit", () => {
    assert.deepEqual(rememberWorkspace(["a", "b"], "b", 8), ["b", "a"]);
    assert.deepEqual(rememberWorkspace(["a", "b", "c"], "d", 3), ["d", "a", "b"]);
    assert.equal(workspaceLabel("/Users/notes/Cerebelo"), "Cerebelo");
  });
});
