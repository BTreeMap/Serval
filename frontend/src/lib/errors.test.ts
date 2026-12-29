import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError, isUnsure, messageOf, statusOf } from "./errors.ts";

const GENERIC = "No response";

test("passes through a message the Control Plane wrote for a human", () => {
    assert.equal(messageOf(new ApiError(404, "snippet not found")), "snippet not found");
});

test("collapses everything else, so runtime vocabulary never reaches the UI", () => {
    // Browser's own words ("Failed to fetch") help nobody.
    assert.equal(messageOf(new TypeError("Failed to fetch")), GENERIC);
    assert.equal(messageOf(new Error("kaboom")), GENERIC);
    assert.equal(messageOf("a bare string"), GENERIC);
    assert.equal(messageOf(null), GENERIC);
    assert.equal(messageOf(undefined), GENERIC);
});

test("an ended sign-in says what to do", () => {
    assert.equal(messageOf(new ApiError(401, "Your session has ended.")), "Reload to sign in");
});

test("only an answer says whether a change was made", () => {
    assert.equal(statusOf(new ApiError(400, "bad cursor")), 400);
    for (const error of [new ApiError(), new ApiError(500, "Request failed."), new TypeError("x")]) assert.equal(isUnsure(error), true);
    for (const status of [400, 401, 404]) assert.equal(isUnsure(new ApiError(status, "no")), false);
});
