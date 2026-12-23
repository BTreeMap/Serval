import { test } from "node:test";
import assert from "node:assert/strict";
import { formatLargeSize } from "./format.ts";

test("rounds large sizes to two digits and moves to gigabytes", () => {
    const digits = (bytes: number) => formatLargeSize(bytes).replace(/[^0-9]/g, "");
    assert.equal(digits(1_048_896), "1");
    assert.equal(digits(32_778_000), "33");
    assert.equal(digits(6_553_600_000), "66");
    assert.notEqual(formatLargeSize(5e6), formatLargeSize(5e9));
});
