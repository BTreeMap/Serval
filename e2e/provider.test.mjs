// The identity provider is somebody else's server. Takes a minute: Serval asks for keys every half minute at most.
import assert from "node:assert/strict";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { path, until } from "./world.mjs";

test("a provider that is away, and later has a new key", (t) => path(t, serval({ isProviderAway: true }), async (w) => {
  const ann = await w.person("ann");
  const isIn = () => until(async () => {
    await ann.open();
    return ann.button("ann@example.org").isVisible();
  }, "sign-in");
  await ann.open();
  await ann.button("Sign in").waitFor();
  w.provider.isAway = false;
  await isIn();
  const id = await ann.creates({ title: "notes", text: "a text" });
  // whoever has a token of known key gets in while provider is away
  w.provider.isAway = true;
  await ann.open();
  await ann.lists(["notes"]);
  assert.equal((await w.judge.read(id)).body, "a text");
  w.provider.isAway = false;
  w.provider.turn();
  await isIn();
  // key may have come between person and list of that page
  await ann.open();
  await ann.lists(["notes"]);
}));
