// What people do with snippets: write one, hand out its link, change it, go back, find it again.
import assert from "node:assert/strict";
import { test } from "node:test";
import { TEXT, serval } from "./app.mjs";
import { ENGINE, path, until } from "./world.mjs";

const CLOUD_CONFIG = "#cloud-config\nhostname: {{name}}\ntimezone: {{zone}}\npackages:\n  - git\n";

test("one file for many machines", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  await ann.sees("No snippets yet");
  const id = await ann.creates({ title: "cloud-init.yaml", description: "First boot", text: CLOUD_CONFIG });
  await ann.lists(["cloud-init.yaml"]);

  // as `curl` gets it: directly, and through a CDN
  const gets = async (query, file = "") => {
    const { status, body } = await w.judge.read(id, { query, file });
    assert.equal(status, 200);
    const through = await fetch(`http://127.0.0.1:${w.cdn.server.address().port}/${id}${file && `/${file}`}${query && `?${query}`}`);
    assert.equal(await through.text(), body);
    return body;
  };
  assert.equal(await gets("name=attic&zone=Europe/Helsinki"), "#cloud-config\nhostname: attic\ntimezone: Europe/Helsinki\npackages:\n  - git\n");
  assert.equal(await gets("name=b%C3%BCro+2"), "#cloud-config\nhostname: b\u00fcro 2\ntimezone: {{zone}}\npackages:\n  - git\n");
  assert.equal(await gets("", "user-data.yaml"), CLOUD_CONFIG);

  // next request after an edit has new text, at same address
  // name is there at once, before server has said a word
  const pressed = performance.now();
  w.lag = 3000;
  await ann.row("cloud-init.yaml").locator("a.what").click();
  await ann.page.getByRole("heading", { name: "cloud-init.yaml", level: 1 }).waitFor();
  assert.ok(performance.now() - pressed < w.lag);
  w.lag = 0;
  await ann.shows(CLOUD_CONFIG);
  await ann.sees("First boot");
  await ann.button("More", ann.page.locator(".head")).click();
  assert.equal(await ann.copies(() => ann.pick("Copy text")), CLOUD_CONFIG);
  await ann.press("Edit");
  await ann.edits({ text: `${CLOUD_CONFIG}  - htop\n` });
  await ann.shows(`${CLOUD_CONFIG}  - htop\n`);
  assert.match(await gets("name=attic"), /hostname: attic\n.*- htop\n$/s);
  await ann.remembers([[2, false], [1, true]]);

  // one version for clients that must always get same bytes
  await ann.button("More", ann.page.locator("li.time").nth(1)).click();
  const first = await ann.copies(() => ann.pick("Copy link"));
  assert.ok(first.startsWith(`${TEXT}/`) && !first.endsWith(id));
  // its text, too, without a change to anything
  const old = ann.page.locator("li.time").nth(1);
  await ann.button("More", old).click();
  assert.equal(await ann.copies(() => ann.pick("Copy text")), CLOUD_CONFIG);
  await ann.button("More", old).click();
  await ann.pick("Show text");
  await until(async () => assert.equal(await old.locator("pre").textContent(), CLOUD_CONFIG) ?? true);
  await ann.button("More", old).click();
  await ann.pick("Hide text");
  await old.locator("pre").waitFor({ state: "detached" });
  await ann.shows(`${CLOUD_CONFIG}  - htop\n`);

  await ann.press("Restore version 1");
  await ann.remembers([[3, false], [2, true], [1, false]]);
  assert.equal(await gets(""), CLOUD_CONFIG);
  await ann.press("Restore version 2");
  await ann.remembers([[4, false], [3, true], [2, false], [1, true]]);
  assert.equal((await w.judge.read(first.slice(TEXT.length + 1))).body, CLOUD_CONFIG);

  // from list: text and link, and page of link itself
  await ann.open();
  await ann.button("More", ann.row("cloud-init.yaml")).click();
  assert.equal(await ann.copies(() => ann.pick("Copy text")), `${CLOUD_CONFIG}  - htop\n`);
  assert.equal(await ann.copies(() => ann.button("Copy link", ann.row("cloud-init.yaml")).click()), `${TEXT}/${id}`);
  await ann.button("More", ann.row("cloud-init.yaml")).click();
  assert.equal(await ann.page.getByRole("menuitem", { name: "Open" }).getAttribute("href"), `${TEXT}/${id}`);

  // list knows of an edit, though it was read a moment ago: here all happens in one
  await ann.page.clock.setFixedTime(new Date());
  await ann.open();
  await ann.row("cloud-init.yaml").locator("a.what").click();
  await ann.press("Edit");
  await ann.edits({ title: "first-boot.yaml" });
  await ann.button("Edit").waitFor();
  await ann.link("Back").click();
  await ann.lists(["first-boot.yaml"]);
}));

/** Text that a browser would run, an editor would change, or a template could trip over. */
const TEXTS = {
  "script": "<script>document.title = 'it ran'</script><img src=x onerror=\"document.title = 'it ran'\">",
  "spaces": "  begins and ends with spaces  \n\n\n",
  "one character": "x",
  "languages": "\u65e5\u672c\u8a9e \u0627\u0644\u0639\u0631\u0628\u064a\u0629 \ud83e\udd8a \u00e9t\u00e9 \u0000".slice(0, -2),
  "braces": "{{}} {{ name }} {{{name}}} {{na-me}} {{name}}{{name}} {{name",
  "tabs": "a\tb\n\tc",
};

test("texts of all kinds", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann"), visitor = await w.person();
  await ann.open();
  for (const [title, text] of Object.entries(TEXTS)) {
    const id = await ann.creates({ title, text, ...(title === "script" && { type: "HTML" }) });
    assert.equal((await w.judge.read(id)).body, text, title);
    for (const query of ["name=Ann", "name=%7B%7Bname%7D%7D", "name=", "name=a&name=b", "=x&&name=%FF"]) await w.judge.read(id, { query });
    for (const file of ["install.sh", "a.JSON", "page.html", "no-extension", "%2e%2e%2f.txt", "x.unknown"]) await w.judge.read(id, { file });
    // opened in a browser it is a text, whatever it holds
    await visitor.page.goto(`${TEXT}/${id}`);
    assert.notEqual(await visitor.page.title(), "it ran");
    assert.equal(await visitor.page.evaluate(() => origin).catch(() => "null"), "null");
  }
  await ann.lists(Object.keys(TEXTS).toReversed());
  for (const [title, text] of Object.entries(TEXTS)) {
    await ann.row(title).locator("a.what").click();
    await ann.shows(text);
    await ann.link("Back").click();
  }
  // type of one's own, and no type
  const type = ann.page.getByLabel("Content type");
  for (const [typed, served] of [["text/x-rust", "text/x-rust"], ["", "text/plain; charset=utf-8"]]) {
    await ann.goesHome();
    if (await ann.button("New snippet").isVisible()) await ann.press("New snippet");
    const id = await ann.creates({ title: ` main.rs ${served} `, text: "fn main() {}", type: typed });
    await ann.row(`main.rs ${served}`).waitFor();
    assert.equal((await w.judge.read(id)).headers["content-type"], served);
    await w.judge.rest();
    assert.equal(w.judge.snippets.get(id).title, `main.rs ${served}`);
    await ann.choose(`main.rs ${served}`, "Edit");
    assert.equal(await type.inputValue(), served);
    await ann.goesHome();
  }
  // without a title it goes by its id
  const id = await ann.creates({ text: "untitled" });
  await until(async () => assert.equal((await ann.rows())[0], id.slice(0, 8)) ?? true);
}));

test("a long text", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  // few lines: Chrome lays out a text field in time that grows with square of its lines
  const text = `${"0123456789 \u65e5\u672c\u8a9e {{name}} ".repeat(2000)}\n`.repeat(40);
  const id = await ann.creates({ title: "log", text });
  assert.equal((await w.judge.read(id)).body, text);
  await w.judge.read(id, { query: "name=x" });
  // page says how much is too much, and keeps what was pasted
  await ann.create({ title: "too long", text: "x".repeat(2 * 1024 * 1024 + 3) });
  await ann.sees("Text is 3 characters too long");
  assert.deepEqual(await ann.wrong(), ["Text"]);
  assert.equal((await ann.field("Text").inputValue()).length, 2 * 1024 * 1024 + 3);
  if (ENGINE !== "chromium") return;
  // typing goes on after a log of 13,000 lines: one rule of style is enough to make Chromium look at each of them for each key
  await ann.open();
  await ann.writes({ text: `${"0123456789 ".repeat(7)}\n`.repeat(13_000) });
  await ann.rests();
  const pressed = performance.now();
  await ann.field("Text").press("a");
  await ann.rests();
  assert.ok(performance.now() - pressed < 1000, `a key took ${performance.now() - pressed} ms`);
}));

test("what a person gets wrong", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  await ann.press("Create");
  assert.equal(await ann.page.evaluate(() => document.activeElement.ariaLabel), "Text");
  // cause stands over field that has it, whatever was typed stays, and next key takes cause away
  const draft = { title: "a title", description: "what it is for", text: "a text" };
  for (const [name, change, why] of [["Title", { title: "x".repeat(257) }, "1 character too long"], ["Description", { description: "x".repeat(4100) }, "4 characters too long"]]) {
    await ann.create({ ...draft, ...change });
    await ann.sees(why);
    assert.deepEqual(await ann.wrong(), [name]);
    assert.equal(await ann.field("Text").inputValue(), draft.text);
    await ann.field(name).press("End");
    await ann.field(name).press("x");
    assert.deepEqual(await ann.wrong(), []);
  }
  await ann.create({ ...draft, type: "x".repeat(300) });
  await ann.sees("44 characters too long");
  await ann.writes({ type: "text/x" });
  // Firefox lets nobody type that
  if (ENGINE !== "firefox") {
    w.judge.expect("400 POST /api/snippets");
    await ann.create({ ...draft, text: "a\0b" });
    await ann.sees("Contains a NUL character");
    assert.deepEqual(await ann.wrong(), ["Text"]);
  }
  await ann.creates(draft);

  // nothing changed, nothing saved
  await ann.choose("a title", "Edit");
  await ann.edits({});
  await ann.shows("a text");
  await ann.remembers([[1, false]]);
  assert.equal(w.journal.filter((line) => line.includes(" PATCH ")).length, 0);
  // only what is not text: no version
  await ann.press("Edit");
  await ann.edits({ title: "another", description: "", type: "JSON" });
  await ann.page.getByRole("heading", { name: "another", level: 1 }).waitFor();
  await ann.remembers([[1, false]]);
  // text that can answer with much more than it holds: advice, and no refusal
  await ann.open();
  await ann.writes({ title: "wide", text: "{{name}} ".repeat(63) });
  assert.equal(await ann.page.getByRole("note").count(), 0);
  await ann.writes({ text: "{{name}} ".repeat(1000) });
  await ann.sees("{{name}} appears 1,000 times. A 16 KB value makes the response 16 MB.");
  await ann.creates({});
  await ann.row("wide").locator("a.what").click();
  // Cancel saves nothing
  await ann.press("Edit");
  await ann.writes({ text: "never saved" });
  await ann.press("Cancel");
  await ann.shows("{{name}} ".repeat(1000));
}));

test("a long list, and a long past", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const titles = Array.from({ length: 130 }, (_, i) => `file-${i}.txt`), ids = [], long = "a line\n".repeat(200);
  for (const title of titles) ids.push((await ann.asks("POST", "/api/snippets", { title, content: title === "file-20.txt" ? long : title }))[1].id);
  await ann.open();
  const showsMore = async (count, rows = () => ann.rows()) => {
    await ann.press("Show more");
    await until(async () => (await rows()).length === count);
  };
  await showsMore(100);
  // goes on where it was, though server was updated meanwhile
  await w.kill("SIGTERM");
  await w.boot();
  await showsMore(130);
  await ann.lists(titles.toReversed());

  // back to where one was in the list, by either Back. Page between is long, too, and starts at its top.
  const place = () => ann.page.evaluate(() => scrollY), one = () => ann.row("file-20.txt").locator("a.what");
  for (const back of [() => ann.page.goBack(), () => ann.link("Back").click()]) {
    await one().scrollIntoViewIfNeeded();
    const before = await place();
    assert.ok(before > 1000);
    await one().click();
    await ann.page.getByRole("heading", { name: "file-20.txt" }).waitFor();
    assert.equal(await place(), 0);
    // through its form and back again
    await ann.press("Edit");
    await ann.press("Cancel");
    await ann.shows(long);
    await back();
    await ann.lists(titles.toReversed());
    await until(async () => assert.equal(await place(), before) ?? true);
  }
  // letters of a search are no steps, and with a key the arrow opens a tab, as links do
  await one().click();
  await ann.goesHome();
  await ann.press("Search");
  await ann.page.getByRole("searchbox").pressSequentially("file-1", { delay: 30 });
  await until(() => ann.page.url().endsWith("?q=file-1"));
  await ann.page.getByRole("searchbox").fill("x".repeat(300));
  await ann.sees("44 characters too long");
  await ann.page.goBack();
  await ann.page.getByRole("heading", { name: "file-20.txt" }).waitFor();
  const [beside] = await Promise.all([ann.page.context().waitForEvent("page"), ann.link("Back").click({ modifiers: ["Control"] })]);
  await beside.close();
  await ann.shows(long);
  await ann.open();
  // another list starts at its top, though it is as long
  const root = await w.person("root");
  await root.open();
  await root.choose("file-85.txt", "All by this user");
  await until(() => root.page.url().includes("by="));
  await until(async () => (await root.page.evaluate(() => scrollY)) === 0, "top of list");

  await ann.press("Search");
  await ann.page.getByRole("searchbox").fill("FILE-12");
  await ann.lists(["file-129.txt", "file-128.txt", "file-127.txt", "file-126.txt", "file-125.txt", "file-124.txt", "file-123.txt", "file-122.txt", "file-121.txt", "file-120.txt", "file-12.txt"]);
  await ann.page.reload();
  await until(async () => (await ann.rows()).length === 11);
  assert.equal(await ann.page.getByRole("searchbox").inputValue(), "FILE-12");
  // by id, as it stands in a link that somebody has
  await ann.page.getByRole("searchbox").fill(ids[7].slice(5, 25));
  await ann.lists(["file-7.txt"]);
  await ann.page.getByRole("searchbox").fill("100%_nothing");
  await ann.sees("Nothing found");
  // closed is not hidden: all are back
  await ann.press("Search");
  await until(async () => (await ann.rows()).length === 50);

  // an edit brings it to top, and every version stays
  for (let i = 1; i <= 120; i++) await ann.asks("PATCH", `/api/snippets/${ids[3]}`, { content: `version ${i}` });
  await ann.open();
  assert.equal((await ann.rows())[0], "file-3.txt");
  await ann.row("file-3.txt").locator("a.what").click();
  await until(async () => (await ann.versions()).length === 50);
  // somebody else saves meanwhile: numbers stay with their versions
  await ann.asks("PATCH", `/api/snippets/${ids[3]}`, { content: "version 121" });
  await showsMore(100, () => ann.versions());
  await showsMore(121, () => ann.versions());
  assert.deepEqual((await ann.versions()).map(([number]) => number), Array.from({ length: 121 }, (_, i) => 121 - i));
  await ann.press("Restore version 1");
  await until(async () => assert.deepEqual((await ann.versions())[0], [123, false]) ?? true);
  await ann.shows("file-3.txt");
}));
