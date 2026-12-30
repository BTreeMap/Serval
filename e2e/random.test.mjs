// Random use of Serval. What people write, edit and look for, while others read it.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { INCIDENTS, wander } from "./random.mjs";
import { path } from "./world.mjs";

const TITLES = ["notes", "config.yaml", "notes", "a/b 100%_\u00e4", " "];
const TEXTS = ["one", "two {{name}}", "{{name}}{{other}}{{name}}\n", "one\n\n", "\u65e5\u672c\u8a9e {{name}}", `${"long line ".repeat(500)}\n`.repeat(3)];
const RUBBISH = ["", " ", "a\0b", "x".repeat(1100), "'; DROP TABLE routes; --", "{{", "<b>"];
const words = (field) => [...(field === "Text" ? [...TEXTS, ...TEXTS] : TITLES), ...RUBBISH];

const DEEDS = {
  async "writes a snippet"(tab, choose) {
    await tab.link("Serval").click();
    await tab.create({ text: choose.one(TEXTS), title: choose.may(0.8) ? choose.one(TITLES) : undefined, type: choose.may(0.2) ? "JSON" : undefined });
    if (choose.may(0.5)) await tab.press("Copy link");
  },
  async "opens a snippet"(tab, choose) {
    await tab.link("Serval").click();
    const rows = tab.page.locator("li.row a.what");
    await rows.nth(choose.upTo(Math.min(8, await rows.count()))).click();
  },
  async "changes a snippet"(tab, choose) {
    await DEEDS["opens a snippet"](tab, choose);
    await tab.press("Edit");
    await tab.edits({ text: choose.may(0.8) ? choose.one(TEXTS) : undefined, title: choose.may(0.3) ? choose.one(TITLES) : undefined, type: choose.may(0.2) ? choose.one(["JSON", "Plain text"]) : undefined });
  },
  async "brings a version back"(tab, choose) {
    await DEEDS["opens a snippet"](tab, choose);
    const all = tab.button(/^Restore version/);
    await all.nth(choose.upTo(await all.count())).click();
  },
  async "looks at a version"(tab, choose) {
    await DEEDS["opens a snippet"](tab, choose);
    await tab.button("More", tab.page.locator("li.time").last()).click();
    await tab.pick("Show text");
  },
  async "searches"(tab, choose) {
    await tab.link("Serval").click();
    if (!(await tab.page.getByRole("searchbox").isVisible())) await tab.press("Search");
    await tab.page.getByRole("searchbox").fill(choose.one([...TITLES, "NOTES", "%"]));
  },
};

test("random use", (t) => path(t, serval(), async (w) => {
  w.judge.isRandom = true;
  w.judge.mayFail = true;
  w.judge.expect("control plane internal error", "data plane delivery query failed", "error occurred while testing the connection");
  // each in a window of its own: tab in background is drawn once a second
  const tabs = [];
  for (const name of ["ann", "ann", "joe", "root", "root"]) tabs.push(await w.person(name));
  for (const tab of tabs) await tab.open();
  const tags = new Map();
  const reader = async (choose) => {
    const snippets = [...w.judge.snippets.values()];
    const id = choose.may(0.1) || !snippets.length ? "A".repeat(64) : choose.may(0.7) ? choose.one(snippets).id : choose.one(choose.one(snippets).versions).hash;
    const query = choose.one(["", "", "name=Ann", "name=a%26b&other=", "none=1"]), file = choose.may(0.2) ? choose.one(["a.json", "b", "c.html"]) : "", key = `${id}/${file}?${query}`;
    const { headers } = await w.judge.read(id, { query, file, method: choose.may(0.1) ? "HEAD" : "GET", tag: choose.may(0.5) ? tags.get(key) : undefined });
    if (headers?.etag) tags.set(key, headers.etag);
  };
  await wander(w, { tabs, words, deeds: DEEDS, home: (tab) => tab.open(), beside: [reader, reader, reader, reader], incidents: INCIDENTS(w, { loses: /^(POST|PATCH) / }) });
  // no page is opened anew: each still does what it is for
  for (const [i, tab] of tabs.entries()) {
    await tab.page.keyboard.press("Escape");
    // what was under way ends, and what failed is there once it is asked again, but for a search that is too long
    await tab.rests();
    const again = tab.button("Try again");
    if ((await again.count()) && !(await tab.page.getByText(/too long$/).count())) {
      await again.first().click();
      await tab.rests();
      assert.equal(await again.count(), 0);
    }
    await tab.goesHome();
    // form still holds what they typed
    await tab.creates({ title: `last ${i}`, description: "", text: "last", type: "Plain text" });
  }
  await w.judge.rest();
  for (const tab of tabs) await tab.agrees();
}, 15));
