// What a person and a reader have when something between them and the texts breaks: an answer, the database, the server.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { ENGINE, path } from "./world.mjs";

test("answers that get lost", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  // page that does not know how one signs in asks again
  w.lose(/^GET \/api\/auth-info/);
  await ann.open();
  await ann.sees("No response");
  await ann.press("Try again");
  await ann.sees("No snippets yet");
  w.lose(/^POST \/api\/snippets/);
  await ann.create({ title: "notes", text: "one" });
  await ann.sees("No response");
  // it was made all the same, and page finds that out
  await ann.lists(["notes"]);
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["notes", "one"]);

  await ann.choose("notes", "Edit");
  w.lose(/^PATCH /);
  await ann.edits({ text: "two" });
  await ann.sees("No response");
  assert.equal(await ann.field("Text").inputValue(), "two");
  // same again, and there is one version of it
  await ann.press("Save");
  await ann.shows("two");
  await ann.remembers([[2, false], [1, true]]);
  w.lose(/^POST .*\/restore/);
  await ann.press("Restore version 1");
  await ann.sees("No response");
  await ann.remembers([[3, false], [2, true], [1, false]]);
  // browser asks again by itself, and nobody notices
  w.lose(/^POST .*\/restore/, { isSilent: true });
  await ann.press("Restore version 2");
  await ann.remembers([[4, false], [3, true], [2, false], [1, true]]);
  await ann.press("Edit");
  w.lose(/^PATCH /, { isSilent: true });
  await ann.edits({ title: "more notes", text: "three" });
  if (ENGINE === "webkit") {
    // this one does not
    await ann.sees("No response");
    await ann.press("Save");
  }
  await ann.shows("three");
  await ann.remembers([[5, false], [4, true], [3, true], [2, true], [1, true]]);
  // what was read before stands there, and page says that it is old
  await ann.goesHome();
  await ann.lists(["more notes"]);
  await ann.waits(4);
  w.lose(/^GET \/api\/snippets\/[\w-]{64}$/, { always: true });
  await ann.row("more notes").locator("a.what").click();
  await ann.sees("No response");
  await ann.shows("three");
  // form does not start from it. A failure of a moment ago would show there until page has asked again by itself
  await ann.waits(4);
  await ann.press("Edit");
  await ann.button("Try again").waitFor();
  w.loseNothing();
  await ann.press("Try again");
  await ann.button("Save").waitFor();
  assert.equal(await ann.field("Text").inputValue(), "three");
  // list as well
  await ann.waits(4);
  w.lose(/^GET \/api\/snippets$/, { always: true });
  await ann.goesHome();
  await ann.sees("No response");
  await ann.lists(["more notes"]);
}));

test("a database that goes away and comes back", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const often = await ann.creates({ title: "often read", text: "often {{n}}" }), rare = await ann.creates({ title: "rarely read", text: "rarely" });
  await ann.lists(["rarely read", "often read"]);
  await w.judge.rest();
  // judge has read both: fresh server has read none
  await w.kill("SIGTERM");
  await w.boot();
  for (let i = 0; i < 20; i++) await w.judge.read(often, { query: `n=${i}` });
  w.judge.mayFail = true;
  w.judge.expect("500 ", "control plane internal error", "data plane delivery query failed", "error occurred while testing the connection");
  w.cutDatabase();
  // scripts that fetch a text go on
  for (let i = 0; i < 20; i++) assert.equal((await w.judge.read(often, { query: `n=${i}` })).body, `often ${i}`);
  assert.equal((await w.judge.read(rare)).status, 500);
  // nobody asks database for an id that Serval did not make
  assert.equal((await w.judge.read("A".repeat(64))).status, 404);
  await ann.create({ title: "next", text: "typed" });
  await ann.sees("Request failed");
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["next", "typed"]);
  await ann.lists(["rarely read", "often read"]);
  await ann.open();
  await ann.sees("Request failed");
  await ann.rests();
  w.mendDatabase();
  await ann.press("Try again");
  await ann.lists(["rarely read", "often read"]);
  await ann.creates({ title: "next", text: "typed" });
  assert.equal((await w.judge.read(rare)).body, "rarely");
}));

test("a server that is killed", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ title: "notes", text: "one" });
  await ann.choose("notes", "Edit");
  await ann.writes({ text: "two" });
  await w.judge.rest();
  await w.kill();
  await ann.press("Save");
  await ann.sees("No response");
  await w.boot();
  await w.judge.startsAgain();
  // page that stood there all the time goes on
  await ann.press("Save");
  await ann.shows("two");
  await ann.remembers([[2, false], [1, true]]);
  assert.equal((await w.judge.read(id)).body, "two");
}));
