import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// Vite copies `public/` unread: broken file passes typecheck, lint and build.

const root = join(import.meta.dirname, "..");
const read = (path: string) => readFileSync(join(root, path), "utf8");

const FAVICON = "public/favicon.svg";

test("the favicon exists and is not empty", () => {
    // Empty file would pass all below.
    assert.ok(read(FAVICON).trim().length > 0);
});

test("the favicon is a single well-formed svg root", () => {
    const svg = read(FAVICON).trim();
    assert.match(svg, /^<svg\s/);
    assert.ok(svg.endsWith("</svg>"), "must close its root element");
    assert.equal(svg.match(/<svg[\s>]/g)?.length, 1, "exactly one root element");
});

test("no comment in the favicon contains a double hyphen", () => {
    // `--` in XML comment = parser error instead of icon.
    for (const [, body] of read(FAVICON).matchAll(/<!--([\s\S]*?)-->/g)) {
        assert.ok(!body.includes("--"), `illegal "--" inside comment: ${body.trim()}`);
    }
});

test("every local asset index.html declares is actually present", () => {
    const html = read("index.html");
    const hrefs = [...html.matchAll(/(?:href|src)="(\/[^"]+)"/g)].map(([, h]) => h);
    // Vite serves it from src/.
    const assets = hrefs.filter((h) => !h.startsWith("/src/"));
    assert.ok(assets.length > 0, "expected at least one declared public asset");
    assert.ok(assets.includes("/favicon.svg"), "the favicon link must not be dropped");
    for (const asset of assets) {
        assert.ok(read(`public${asset}`).length > 0, `${asset} is declared but missing`);
    }
});

test("the drawn face is the icon", () => {
    const face = read("src/face.tsx");
    const icon = read(FAVICON);
    const paths = [...face.matchAll(/ d="([^"]+)"/g)].map(([, d]) => d);
    const eyes = [...face.matchAll(/\[([\d.]+), ([\d.]+)\]/g)];
    assert.ok(paths.length > 0 && eyes.length > 0);
    for (const d of paths) assert.ok(icon.includes(`d="${d}"`), d);
    for (const [, x, y] of eyes) assert.ok(icon.includes(`cx="${x}" cy="${y}"`), `${x} ${y}`);
});
