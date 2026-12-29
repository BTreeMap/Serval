// What a CDN, a browser and a script keep of a text, and what sends them back for more.
import assert from "node:assert/strict";
import { test } from "node:test";
import { TEXT, serval } from "./app.mjs";
import { path } from "./world.mjs";

const PLAIN = "text/plain; charset=utf-8", JSON_TYPE = "application/json";

test("a text behind a CDN", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ title: "motd", text: "Hello {{name}}" });
  /** Text and type as a client gets them, and what CDN had to ask Serval for that. */
  const gets = async (path) => {
    const before = w.cdn.asked.length;
    const r = await fetch(`http://127.0.0.1:${w.cdn.server.address().port}/${path}`);
    return [await r.text(), r.headers.get("content-type"), ...w.cdn.asked.slice(before).map(([status]) => status)];
  };
  assert.deepEqual(await gets(id), ["Hello {{name}}", PLAIN, 200]);
  assert.deepEqual(await gets(id), ["Hello {{name}}", PLAIN, 304]);
  assert.ok(w.cdn.asked.at(-1)[1] === 0);
  for (const name of ["Ann", "Joe"]) {
    assert.deepEqual(await gets(`${id}?name=${name}`), [`Hello ${name}`, PLAIN, 200]);
    assert.deepEqual(await gets(`${id}?name=${name}`), [`Hello ${name}`, PLAIN, 304]);
  }

  // whatever a client sees of a change, it sees at once
  await ann.choose("motd", "Edit");
  await ann.edits({ text: "Welcome {{name}}" });
  await ann.shows("Welcome {{name}}");
  assert.deepEqual(await gets(id), ["Welcome {{name}}", PLAIN, 200]);
  assert.deepEqual(await gets(`${id}?name=Ann`), ["Welcome Ann", PLAIN, 200]);
  await ann.press("Edit");
  await ann.edits({ type: "JSON" });
  await ann.button("Edit").waitFor();
  for (const [path, text] of [[id, "Welcome {{name}}"], [`${id}?name=Ann`, "Welcome Ann"]]) {
    assert.deepEqual(await gets(path), [text, JSON_TYPE, 200]);
    assert.deepEqual(await gets(path), [text, JSON_TYPE, 304]);
  }
  // title is nothing that a client sees
  await ann.press("Edit");
  await ann.edits({ title: "greeting" });
  await ann.page.getByRole("heading", { name: "greeting", level: 1 }).waitFor();
  assert.deepEqual(await gets(id), ["Welcome {{name}}", JSON_TYPE, 304]);
  await ann.press("Restore version 1");
  await ann.remembers([[3, false], [2, true], [1, false]]);
  assert.deepEqual(await gets(id), ["Hello {{name}}", JSON_TYPE, 200]);

  // a version stays what it is: nobody asks twice
  await ann.button("More", ann.page.locator("li.time").first()).click();
  const version = (await ann.copies(() => ann.pick("Copy link"))).slice(TEXT.length + 1);
  assert.deepEqual(await gets(version), ["Hello {{name}}", PLAIN, 200]);
  assert.deepEqual(await gets(version), ["Hello {{name}}", PLAIN]);
}));

test("clients that send their tags back", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ title: "motd", text: "Hello {{name}}" });
  const tagOf = async (query) => (await w.judge.read(id, { query })).headers.etag;
  const plain = await tagOf(""), named = await tagOf("name=Ann");
  assert.equal(new Set([plain, named, await tagOf("name=Joe")]).size, 3);
  for (const [tag, status] of [[plain, 304], [`W/${plain}`, 304], [`"a", ${plain}`, 304], [`"a",W/${plain} , "b"`, 304], [`"a", "b"`, 200], [named, 200], [plain.slice(1, -1), 200], [`${plain.slice(0, -2)}"`, 200], ["", 200]])
    for (const method of ["GET", "HEAD"]) assert.equal((await w.judge.read(id, { tag, method })).status, status, `${method} ${tag}`);

  // browser shows what is true now, though it has a copy
  const visitor = await w.person();
  const shows = async (text) => {
    await visitor.page.goto(`${TEXT}/${id}?name=Ann`);
    assert.equal(await visitor.page.locator("pre").textContent(), text);
  };
  await shows("Hello Ann");
  await shows("Hello Ann");
  await ann.asks("PATCH", `/api/snippets/${id}`, { content: "Welcome {{name}}" });
  await shows("Welcome Ann");
}));
