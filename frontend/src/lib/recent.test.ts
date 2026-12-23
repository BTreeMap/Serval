import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { forget, forgetAll, recall, remember } from "./recent.ts";

afterEach(forgetAll);

test("the newest value of a key is recalled, until it is forgotten", () => {
    assert.equal(recall("a"), undefined);
    remember("a", 1);
    assert.equal(remember("a", 2), 2);
    assert.equal(recall("a"), 2);
    forget("a");
    assert.equal(recall("a"), undefined);
});

test("what was read longest ago leaves first, and reading a key again renews it", () => {
    for (let i = 0; i < 100; i++) remember(`${i}`, i);
    remember("0", 0);
    remember("one more", 100);
    assert.equal(recall("0"), 0);
    assert.equal(recall("1"), undefined);
    assert.equal(recall("2"), 2);
});

test("signing out leaves nothing", () => {
    remember("a", 1);
    remember("b", 2);
    forgetAll();
    assert.equal(recall("a") ?? recall("b"), undefined);
});
