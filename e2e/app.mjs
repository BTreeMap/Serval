// What `world.mjs` needs to know of Serval, and what a person does on its page.
//
//   SERVAL   server binary (default target/release/serval)
import assert from "node:assert/strict";
import http from "node:http";
import { resolve } from "node:path";
import { buffer } from "node:stream/consumers";
import { Judge, newestFirst } from "./judge.mjs";
import { Person } from "./person.mjs";
import { ENGINE, PATIENT, until } from "./world.mjs";

/** Public address of data plane. Only on this machine. */
export const TEXT = "http://text.example.com";

/** As a CDN in front of data plane does: keeps what it may, asks again when it has to, and marks tags as weak, since it
 * compresses. `asked`: [status, bytes] that it got from Serval. */
class Cdn {
  asked = [];
  #kept = new Map();

  constructor(w) {
    this.server = http.createServer(PATIENT, async (q, r) => {
      const kept = this.#kept.get(q.url);
      if (kept?.headers["cache-control"].includes("immutable")) return void r.writeHead(200, kept.headers).end(kept.body);
      const start = performance.now(), tag = kept?.headers.etag ?? q.headers["if-none-match"];
      const ask = http.request({ port: w.ports.public, host: "127.0.0.1", method: q.method, path: q.url, headers: { ...(tag && { "if-none-match": tag }) } }, async (answer) => {
        const bytes = await buffer(answer).catch(() => undefined);
        if (!bytes) return void r.destroy();
        const { statusCode: status, headers } = answer;
        this.asked.push([status, bytes.length]);
        w.judge.heard(q.url, { status, headers, body: bytes.toString(), start, end: performance.now(), method: q.method, tag });
        if (status === 304 && kept) return void r.writeHead(200, kept.headers).end(kept.body);
        if (headers.etag) headers.etag = `W/${headers.etag}`;
        if (status === 200 && q.method === "GET") this.#kept.set(q.url, { headers, body: bytes });
        r.writeHead(status, headers).end(bytes);
      });
      ask.on("error", () => r.destroy());
      ask.end();
    });
  }
}

/** `mode`: how people sign in. `env`: other settings. `database`: file that fills it before server runs. `isProviderAway`: when server starts. */
export const serval = ({ mode = "cloudflare", env = {}, database, isProviderAway } = {}) => ({
  database,
  isProviderAway,
  binary: resolve(process.env.SERVAL ?? "target/release/serval"),
  ready: { api: /control_plane=\S+:(\d+)/, public: /data_plane=\S+:(\d+)/ },
  isBehindAccess: () => mode === "cloudflare",
  judge: (w) => new Judge(w, { isOpen: mode === "none", mayLackKeys: isProviderAway }),
  names: (w) => ({ "text.example.com": w.cdn.server.address().port }),
  person: (w, page, name) => new ServalPerson(w, page, name),
  async env(w) {
    const { provider } = w;
    provider.knows("ann", { sub: "a11ce000-1111-4111-8111-111111111111" });
    provider.knows("joe", { sub: "70e00000-2222-4222-8222-222222222222" });
    provider.knows("root", { sub: "70070000-3333-4333-8333-333333333333" });
    provider.knows("judge", { sub: "70d6e000-4444-4444-8444-444444444444" });
    provider.redirect = `${w.origin}/auth/callback`;
    /** From command line, as whoever runs the server does. */
    w.promotes = async (name) => {
      const { sub } = provider.people.get(name);
      await w.run("admin", "promote", sub);
      w.judge.admins.add(sub);
    };
    w.cdn = new Cdn(w);
    w.cdn.server.listen(0, "127.0.0.1");
    await until(() => w.cdn.server.address());
    const signIn = {
      cloudflare: { CLOUDFLARE_TEAM_DOMAIN: provider.issuer, CLOUDFLARE_AUDIENCE: provider.audience },
      oauth: { OAUTH_ISSUER: provider.issuer, OAUTH_AUDIENCE: provider.audience, OAUTH_CLIENT_ID: provider.audience, OAUTH_REDIRECT_URI: provider.redirect },
      none: {},
    };
    return {
      CONTROL_PLANE_ADDR: "127.0.0.1:0", DATA_PLANE_ADDR: "127.0.0.1:0", DATA_PLANE_PUBLIC_URL: TEXT,
      SERVAL_SERVER_SECRET: "a secret for tests only, 32 characters or more", AUTH_MODE: mode, ...signIn[mode], ...env,
    };
  },
  /** No token makes an admin. */
  async prepare(w) {
    if (mode === "none") return w.judge.expect("AUTH_MODE=none");
    for (const name of ["root", "judge"]) await w.promotes(name);
  },
  stop(w) {
    w.cdn.server.closeAllConnections();
    w.cdn.server.close();
  },
});

/** For tests that are same in every app. */
export const app = serval;

/** One tab of somebody. */
class ServalPerson extends Person {
  /** From any page. */
  async goesHome() {
    await this.link("Serval").click();
    await this.button(/^(Create|New snippet)$/).waitFor();
  }

  /** Into form that is open. */
  async writes({ title, description, text, type }) {
    if (title !== undefined) await this.field("Title").fill(title);
    if (description !== undefined) await this.field("Description").fill(description);
    if (text !== undefined) await (ENGINE === "chromium" && text.length > 100_000 ? this.pastes(text) : this.field("Text").fill(text));
    if (type === undefined) return;
    // one of those that page knows, or whatever stands behind "Other"
    const isKnown = /^[A-Z]/.test(type);
    await this.page.getByLabel("Content type").selectOption(isKnown ? type : "Other\u2026");
    if (!isKnown) await this.field("Content type").fill(type);
  }

  /** As people bring a long text. `fill` goes another way, for which Chromium takes 5 GB. */
  async pastes(text) {
    await this.page.evaluate((text) => navigator.clipboard.writeText(text), text);
    await this.field("Text").selectText();
    await this.page.keyboard.press("ControlOrMeta+v");
  }

  async create(draft) {
    if (await this.button("New snippet").isVisible()) await this.press("New snippet");
    await this.writes(draft);
    await this.press("Create");
  }

  /** ... and it is there. Returns its id, from link that page hands out. */
  async creates(draft) {
    await this.create(draft);
    await this.button("New snippet").waitFor();
    const link = await this.copies(() => this.button("Copy link", this.page.locator(".made")).click());
    assert.ok(link.startsWith(`${TEXT}/`), link);
    return link.slice(TEXT.length + 1);
  }

  /** Text and rest are read from form of snippet that is open, changed and saved. */
  async edits(draft) {
    await this.button("Save").waitFor();
    await this.writes(draft);
    await this.press("Save");
  }

  row = (title) => this.page.locator("li.row").filter({ has: this.page.getByText(title, { exact: true }) });

  /** Titles as they stand there, from top. */
  async rows() {
    await this.rests();
    return this.page.locator("li.row .what > :first-child").allInnerTexts();
  }

  /** Page comes to list these, from top. */
  lists = (titles) => until(async () => assert.deepEqual(await this.rows(), titles) ?? true, "list");

  async choose(title, item) {
    await this.button("More", this.row(title)).click();
    await this.pick(item);
  }

  /** Text of snippet that is open. */
  shows = (text) => until(async () => assert.equal(await this.page.locator("main > .group > pre, main pre.paper").first().textContent(), text) ?? true, "text");

  /** [number, whether it can be restored], newest first. */
  async versions() {
    await this.rests();
    return this.page.locator("li.time").evaluateAll((all) => all.map((entry) => [Number(entry.innerText.match(/Version (\d+)/)[1]), Boolean(entry.querySelector("button[aria-label^=Restore]"))]));
  }

  /** Who saved each of them: begin of id, or nothing for oneself. */
  editors = () => this.page.locator("li.time").evaluateAll((all) => all.map((entry) => entry.innerText.match(/ by\s+(\w+)/)?.[1] ?? ""));

  /** Snippet's page comes to remember these. */
  remembers = (expected) => until(async () => assert.deepEqual(await this.versions(), expected) ?? true, "versions");

  /** List has what judge knows, once page is opened anew. */
  async agrees() {
    await this.open();
    const { sub } = this.w.provider.people.get(this.name);
    const mine = [...this.w.judge.snippets.values()].filter((s) => this.w.judge.admins.has(sub) || s.owner === sub);
    await this.lists(mine.sort(newestFirst).slice(0, 50).map((s) => s.title || s.id.slice(0, 8)));
  }
}
