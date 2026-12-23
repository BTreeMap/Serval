import { test } from "node:test";
import assert from "node:assert/strict";
import { day, shortId } from "./words.ts";

test("only a UUID is shortened", () => {
    assert.equal(shortId("9c41e07b-5d2f-4a86-b1c3-7e0f4d9a2b68"), "9c41e07b");
    assert.equal(shortId("local-dev"), "local-dev");
    assert.equal(shortId("9c41e07b-not-a-uuid"), "9c41e07b-not-a-uuid");
});

test("the year shows only when it is not this one", () => {
    const now = new Date(2026, 11, 22).getTime();
    assert.doesNotMatch(day(new Date(2026, 0, 1).getTime(), now), /2026/);
    assert.match(day(new Date(2025, 11, 31).getTime(), now), /2025/);
});
