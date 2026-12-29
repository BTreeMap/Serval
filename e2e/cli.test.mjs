// The command line, on a database that a server uses.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { path } from "./world.mjs";

test("the command line", (t) => path(t, serval({ mode: "oauth" }), async (w) => {
  const id = (name) => w.provider.people.get(name).sub;
  for (const name of ["root", "judge"]) assert.match(await w.run("admin", "demote", id(name)), /^Revoked admin role from \S+\.$/m);
  assert.match(await w.run("admin", "list"), /No users currently hold the admin role/);
  await w.promotes("judge");
  for (let i = 0; i < 2; i++) assert.match(await w.run("admin", "promote", id("ann")), /^Granted admin role to \S+\.$/m);
  assert.deepEqual((await w.run("admin", "list")).trim().split(/\s*\n\s*/), ["Admins (2):", ...[id("judge"), id("ann")].sort()]);
  // whoever mistypes an id must not believe that somebody lost the role
  assert.match(await w.run("admin", "demote", `${id("ann")}x`), /does not hold the admin role/);
  assert.match(await w.run("admin", "list"), /Admins \(2\)/);
  await w.run("admin", "demote", id("ann"));
  assert.match(await w.run("--version"), /^serval \d+\.\d+\.\d+/);
  for (const [words, why] of [[["admin"], /Usage/], [["admin", "promote"], /USER_ID/], [["nonsense"], /unrecognized subcommand/]]) await assert.rejects(w.run(...words), why);
}));
