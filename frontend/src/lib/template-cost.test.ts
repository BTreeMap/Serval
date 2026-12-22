import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { mostRepeatedKey, templateCost } from "./template-cost.ts";

/** The obvious way to count, to check the fast one against. */
function countByRegex(text: string): Map<string, number> {
    const counts = new Map<string, number>();
    for (const [, key] of text.matchAll(/\{\{([A-Za-z0-9_]+)\}\}/g)) {
        counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return counts;
}

function agrees(text: string, limit: number): void {
    const counts = countByRegex(text);
    const most = Math.max(0, ...counts.values());
    const found = mostRepeatedKey(text, limit);
    const label = JSON.stringify(text.slice(0, 200));
    if (most < limit) {
        assert.equal(found, null, label);
    } else {
        assert.equal(found?.count, most, label);
        assert.equal(counts.get(found.key), most, label);
    }
}

test("reads placeholders as the server does", () => {
    const cases = JSON.parse(
        readFileSync(new URL("./placeholder-cases.json", import.meta.url), "utf8"),
    ) as { text: string; mostRepeats: number }[];
    assert.ok(cases.length > 0);
    for (const { text, mostRepeats } of cases) {
        assert.equal(mostRepeatedKey(text, 1)?.count ?? 0, mostRepeats, JSON.stringify(text));
    }
});

test("agrees with a plain count on random text", () => {
    const parts = ["{", "{{", "}", "}}", "{{a}}", "{{b}}", "{{ab}}", "{{a", "a", "_", " ", "é", "中", "😀"];
    let seed = 12345;
    const random = (below: number) => {
        seed ^= seed << 13;
        seed ^= seed >>> 17;
        seed ^= seed << 5;
        return (seed >>> 0) % below;
    };
    for (let run = 0; run < 20_000; run++) {
        const text = Array.from({ length: 1 + random(16) }, () => parts[random(parts.length)]);
        agrees(text.join(""), 1 + random(4));
    }
});

test("finds a repeated key behind any number of others", () => {
    const others = Array.from({ length: 50_000 }, (_, i) => `{{key_${i}}}`).join("");
    agrees(others + "{{hot}}".repeat(70), 64);
    agrees("{{hot}}".repeat(70) + others, 64);
    agrees(others, 64);
});

test("speaks up at 64 repeats of one key, not at many different keys", () => {
    assert.equal(templateCost("{{x}}".repeat(63)), null);
    assert.equal(templateCost(Array.from({ length: 500 }, (_, i) => `{{k${i}}}`).join("")), null);
    assert.deepEqual(templateCost("{{x}}".repeat(64)), {
        key: "x",
        count: 64,
        largestResponse: 64 * 5 + 64 * 16 * 1024,
    });
});
