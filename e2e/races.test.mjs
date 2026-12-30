// Many at once: readers while texts change, and people who save the same thing.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { path } from "./world.mjs";

test("readers while texts change", (t) => path(t, serval(), async (w) => {
  const make = (i) => w.asks("root", "POST", "/api/snippets", { title: `text ${i}`, content: `${i} {{n}}` });
  const ids = (await Promise.all(Array.from({ length: 6 }, (_, i) => make(i)))).map(([, { id }]) => id);
  await w.judge.rest();
  const firsts = ids.map((id) => w.judge.snippets.get(id).versions[0].hash);
  const end = Date.now() + 8000, tags = new Map();
  let reads = 0;
  // every answer has to be true at some moment of its request
  const reader = async (i) => {
    while (Date.now() < end)
      for (const id of ids) {
        const query = i % 2 ? `n=${i}` : "", key = id + query;
        const { headers } = await w.judge.read(id, { query, tag: tags.get(key) });
        tags.set(key, headers.etag);
        reads++;
      }
  };
  const editor = async (id, i) => {
    for (let n = 1; Date.now() < end; n++) {
      if (n % 3 === 0) await w.asks("root", "POST", `/api/snippets/${id}/restore`, { target_hash: firsts[i] });
      else if (n % 3 === 1) await w.asks("root", "PATCH", `/api/snippets/${id}`, { content: `${i} ${n} {{n}}` });
      else await w.asks("root", "PATCH", `/api/snippets/${id}`, { content: `${i} ${n}`, content_type: n % 2 ? "application/json" : "text/plain" });
      await new Promise((done) => setTimeout(done, 20 * i));
    }
  };
  await Promise.all([0, 1, 2, 3].map(reader).concat(ids.map(editor)));
  assert.ok(reads > 500, `${reads} reads`);
}));

test("same text, saved by many at once", (t) => path(t, serval(), async (w) => {
  const statuses = (asked) => Promise.all(asked).then((all) => all.map(([status]) => status));
  for (let round = 0; round < 10; round++) {
    const made = await Promise.all(Array.from({ length: 12 }, (_, i) => w.asks(i % 2 ? "ann" : "joe", "POST", "/api/snippets", { content: `round ${round}` })));
    assert.deepEqual(new Set(made.map(([status]) => status)), new Set([201]));
    assert.equal(new Set(made.map(([, { id }]) => id)).size, 12);
  }
  const [, { id }] = await w.asks("ann", "POST", "/api/snippets", { content: "first" });
  const save = (content) => w.asks("ann", "PATCH", `/api/snippets/${id}`, { content });
  const versions = async () => (await w.asks("ann", "GET", `/api/snippets/${id}`))[1].history_count;
  assert.deepEqual(new Set(await statuses(Array.from({ length: 12 }, () => save("same")))), new Set([200]));
  assert.equal(await versions(), 2);
  assert.deepEqual(new Set(await statuses(Array.from({ length: 12 }, (_, i) => save(`own ${i}`)))), new Set([200]));
  assert.equal(await versions(), 14);
}));

test("one snippet, changed at two devices", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann"), other = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ title: "notes", text: "zero" });
  await ann.choose("notes", "Edit");
  await other.open(`/s/${id}/edit`);
  await other.button("Save").waitFor();
  await ann.edits({ text: "one" });
  await ann.shows("one");
  // knows only first text, and wins all the same: last one counts, and nothing is lost
  await other.edits({ text: "two" });
  await other.shows("two");
  await other.remembers([[3, false], [2, true], [1, true]]);
  // form starts with what is saved, not with what page has shown so far
  assert.equal(await ann.page.locator("pre").first().textContent(), "one");
  await ann.waits(4);
  await ann.press("Edit");
  await ann.button("Save").waitFor();
  assert.equal(await ann.field("Text").inputValue(), "two");
  // and sends only what was changed in it: title that came meanwhile stays
  await other.press("Edit");
  await other.edits({ title: "our notes" });
  await other.page.getByRole("heading", { name: "our notes", level: 1 }).waitFor();
  await ann.edits({ text: "three" });
  await ann.page.getByRole("heading", { name: "our notes", level: 1 }).waitFor();
  await ann.shows("three");
  // twice the same button, as impatient people press it: one snippet
  await ann.open();
  await ann.writes({ title: "twice", text: "twice" });
  w.lag = 200;
  await ann.button("Create").dblclick();
  await ann.press("New snippet");
  await ann.writes({ title: "by key", text: "twice" });
  for (let i = 0; i < 2; i++) await ann.field("Text").press("Control+Enter");
  await ann.button("New snippet").waitFor();
  w.lag = 0;
  await w.judge.rest();
  await ann.open();
  await ann.lists(["by key", "twice", "our notes"]);
}));

test("somebody who goes on while it saves", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ title: "notes", text: "one" });
  await ann.open();
  await ann.row("notes").locator("a.what").click();
  await ann.press("Edit");
  await ann.button("Save").waitFor();
  w.lag = 1000;
  // page reads snippet again once it is saved
  const read = ann.page.waitForResponse((r) => r.request().method() === "GET" && r.url().endsWith(`/api/snippets/${id}`));
  await ann.edits({ text: "two" });
  await ann.goesHome();
  await ann.writes({ text: "next" });
  w.lag = 0;
  await read;
  await ann.lists(["notes"]);
  assert.equal(new URL(ann.page.url()).pathname, "/");
  assert.equal(await ann.field("Text").inputValue(), "next");
  assert.equal((await w.judge.read(id)).body, "two");
}));
