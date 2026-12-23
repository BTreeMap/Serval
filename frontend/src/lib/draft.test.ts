import { test } from "node:test";
import assert from "node:assert/strict";
import { changesFrom, EMPTY } from "./draft.ts";

const saved = { ...EMPTY, title: "Edge proxy", content: "a\r\nb" };

test("an edit sends only what changed", () => {
    assert.deepEqual(changesFrom(saved, { ...saved, title: "" }), { title: "" });
    assert.deepEqual(changesFrom(saved, { ...saved, content: "a\nc", contentType: "text/css" }), { content: "a\nc", content_type: "text/css" });
});

test("an edit that changes nothing sends nothing, so no version is added", () => {
    assert.equal(changesFrom(saved, saved), null);
    assert.equal(changesFrom(saved, { ...saved, content: "a\nb" }), null);
});
