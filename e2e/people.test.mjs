// Who gets in, what each of them sees, and what happens when a sign-in ends in the middle of work.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { path, until } from "./world.mjs";

test("signing in with a provider", (t) => path(t, serval({ mode: "oauth" }), async (w) => {
  const ann = await w.person();
  await ann.open();
  w.provider.isAway = true;
  await ann.press("Sign in");
  await ann.sees("No response");
  w.provider.isAway = false;
  await ann.press("Sign in");
  await ann.link("Cancel").click();
  await ann.sees("The sign-in was cancelled");
  // while a sign-in is under way, answer to another one is worth nothing
  await ann.press("Try again");
  await ann.press("Sign in");
  await ann.link("ann").waitFor();
  await ann.open("/auth/callback?code=stolen&state=guessed");
  await ann.sees("The OAuth state does not match");
  w.provider.nonce = "of another sign-in";
  await ann.press("Try again");
  await ann.press("Sign in");
  await ann.link("ann").click();
  await ann.sees("The OAuth nonce does not match");
  w.provider.nonce = undefined;
  await ann.press("Try again");
  await ann.press("Sign in");
  await ann.link("ann").click();
  await ann.sees("No snippets yet");
  await ann.creates({ title: "notes", text: "a text" });
  // reload and second tab need no sign-in
  await ann.page.reload();
  await ann.lists(["notes"]);
  const tab = await ann.tab();
  await tab.open();
  await tab.lists(["notes"]);

  // answer that provider gave once is worth nothing now
  await ann.open("/auth/callback?code=stolen&state=guessed");
  await ann.sees(/OAuth state/);

  // next person at same computer sees nothing of Ann's
  await ann.open();
  await ann.press("ann@example.org");
  await ann.pick("Sign out");
  await ann.button("Sign in").waitFor();
  await ann.page.reload();
  w.provider.isOpaque = true;
  await ann.press("Sign in");
  await ann.link("joe").click();
  await ann.sees("No snippets yet");
  assert.doesNotMatch(await ann.page.content(), /notes|ann@/);
}));

test("a sign-in that ends during work", (t) => path(t, serval({ mode: "oauth" }), async (w) => {
  const ann = await w.person();
  await ann.open();
  await ann.press("Sign in");
  await ann.link("ann").click();
  await ann.creates({ title: "notes", text: "a text" });
  const isOver = () => ann.page.evaluate((token) => localStorage.setItem("serval.token", token), w.provider.token("ann", { exp: 1 }));
  w.judge.expect("401 ", "Authentication failed");

  // page that cannot be read leads to sign-in, and back to itself
  await isOver();
  await ann.choose("notes", "Edit");
  await ann.sees("Reload to sign in");
  await ann.press("Try again");
  await ann.press("Sign in");
  await ann.link("ann").click();
  await ann.button("Save").waitFor();

  // typed, and then token is over
  await isOver();
  await ann.edits({ text: "another text" });
  await ann.sees("Reload to sign in");
  assert.equal(await ann.field("Text").inputValue(), "another text");
  // other form knows nothing of it
  await ann.open();
  await ann.press("Sign in");
  await ann.link("ann").click();
  await ann.button("Create").waitFor();
  assert.equal(await ann.field("Text").inputValue(), "");
  // this one still has it, and nothing but that: title is as someone else has it now
  const [{ id }] = w.judge.snippets.values();
  assert.equal((await w.asks("root", "PATCH", `/api/snippets/${id}`, { title: "his title" }))[0], 200);
  await ann.open(`/s/${id}/edit`);
  await ann.button("Save").waitFor();
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["his title", "another text"]);
  await ann.press("Save");
  await ann.shows("another text");
  await ann.remembers([[2, false], [1, true]]);
  // saved: form that opens next time is as fresh as ever
  await ann.press("Edit");
  await ann.page.reload();
  await ann.button("Save").waitFor();
  assert.equal(await ann.field("Text").inputValue(), "another text");
}));

test("a sign-in at the proxy that ends during work", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  await ann.creates({ title: "notes", text: "a text" });
  w.signOutOfAccess("ann");
  await ann.create({ title: "more notes", text: "another text" });
  await ann.sees("Reload to sign in");
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["more notes", "another text"]);
  // whoever signs in instead does not see it
  await ann.page.reload();
  await ann.link("joe").click();
  await ann.button("Create").waitFor();
  assert.equal(await ann.field("Text").inputValue(), "");
  w.signOutOfAccess("joe");
  await ann.page.reload();
  await ann.link("ann").click();
  await ann.button("Create").waitFor();
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["more notes", "another text"]);
  await ann.press("Create");
  await ann.press("New snippet");
  await ann.lists(["more notes", "notes"]);
  assert.deepEqual([await ann.field("Title").inputValue(), await ann.field("Text").inputValue()], ["", ""]);
}));

test("members and admins", (t) => path(t, serval(), async (w) => {
  const people = {}, ids = {};
  for (const name of ["ann", "joe", "root"]) {
    people[name] = await w.person(name);
    await people[name].open();
    ids[name] = await people[name].creates({ title: `of ${name}`, text: `text of ${name}` });
  }
  const { ann, joe, root } = people;
  await ann.open();
  await ann.lists(["of ann"]);
  await root.open();
  await root.lists(["of root", "of joe", "of ann"]);
  await root.choose("of joe", "All by this user");
  await root.lists(["of joe"]);
  await root.page.reload();
  await root.lists(["of joe"]);
  await root.page.getByLabel("Created by").selectOption("You");
  await root.lists(["of root"]);
  await root.page.getByLabel("Created by").selectOption("Everyone");
  await root.lists(["of root", "of joe", "of ann"]);
  // whose and what: each stays when other changes
  await root.press("Search");
  // with a space: ids are searched, too, and any short word may be in one of them
  await root.page.getByRole("searchbox").fill("of joe");
  await root.lists(["of joe"]);
  await root.page.getByLabel("Created by").selectOption("You");
  await root.sees("Nothing found");
  await root.page.getByRole("searchbox").fill("of");
  await root.lists(["of root"]);
  await root.open();
  assert.equal(await ann.page.getByLabel("Created by").count(), 0);
  // whoever is not oneself is named: in menu of account, and beside what they changed
  for (const [person, isAdmin] of [[root, true], [ann, false]]) {
    await person.press(`${person.name}@example.org`);
    assert.equal(/\bAdmin\b/.test(await person.page.getByRole("menu").innerText()), isAdmin);
    assert.equal(await person.copies(() => person.pick("Copy user ID")), w.provider.people.get(person.name).sub);
  }
  await root.choose("of ann", "Edit");
  await root.edits({ text: "corrected" });
  await root.shows("corrected");
  await ann.row("of ann").locator("a.what").click();
  await ann.shows("corrected");
  assert.deepEqual(await ann.editors(), ["70070000", ""]);

  // address of somebody else's snippet opens nothing, though its link does
  w.judge.expect("403 ");
  await joe.open(`/s/${ids.ann}`);
  await joe.sees(/This snippet belongs to another user/);
  assert.equal((await w.judge.read(ids.ann)).body, "corrected");
  w.judge.expect("404 ", "400 GET /api/snippets/");
  for (const nobodys of [`/s/${"A".repeat(64)}`, `/s/${"A".repeat(64)}/edit`, "/s/nothing"]) {
    await joe.open(nobodys);
    await joe.sees("This snippet does not exist");
  }

  await w.promotes("joe");
  await joe.open();
  await joe.lists(["of ann", "of root", "of joe"]);
  await joe.choose("of root", "Edit");
  await joe.edits({ title: "of both" });
  await joe.page.getByRole("heading", { name: "of both", level: 1 }).waitFor();
  const { sub } = w.provider.people.get("joe");
  await w.run("admin", "demote", sub);
  w.judge.admins.delete(sub);
  await joe.open();
  await joe.lists(["of joe"]);
}));

test("no sign-in at all", (t) => path(t, serval({ mode: "none" }), async (w) => {
  const someone = await w.person();
  await someone.open();
  await someone.creates({ title: "notes", text: "a text" });
  await someone.choose("notes", "Edit");
  await someone.edits({ text: "another text" });
  await someone.remembers([[2, false], [1, true]]);
}));
