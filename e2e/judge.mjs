// Rules of Serval, written from docs/api.md and docs/operations.md, never from server's code. Judge hears what browsers ask
// and are told, and every text that a client gets. Each answer must fit what was changed before.
import assert from "node:assert/strict";
import { extname } from "node:path";
import { Hearing } from "./hearing.mjs";
import { delay } from "./world.mjs";

export const NOBODY = "local-dev";
export const PLAIN_TEXT = "text/plain; charset=utf-8";
const bytes = (text) => Buffer.byteLength(text ?? "");
const ID = /^[\w-]{64}$/;
/** RFC 3339 to microseconds, which `Date` does not know. */
const micros = (time) => Date.parse(time) * 1000 + Number((time.match(/\.(\d+)/)?.[1] ?? "").padEnd(6, "0").slice(3, 6));
/** Newest version first, then id. `began`: of a change since last look, whose time only server knows. */
export const newestFirst = (a, b) => (b.began ?? 0) - (a.began ?? 0) || b.updated - a.updated || (b.id > a.id ? 1 : b.id < a.id ? -1 : 0);

/** Text as a client gets it. Of a name that comes twice last value counts. */
export const render = (text, query = "") => {
  const values = new Map(new URLSearchParams(query));
  return text.replace(/\{\{(\w+)\}\}/g, (all, name) => values.get(name) ?? all);
};
/** Extension of file name decides, if it says something. */
const FIELDS = ["title", "description", "type"];
const EMPTY = { title: "", description: "", type: PLAIN_TEXT };
const TYPES = { ".json": "application/json", ".yaml": "text/x-yaml", ".yml": "text/x-yaml", ".html": "text/html", ".txt": "text/plain", ".sh": "application/x-sh", ".svg": "image/svg+xml", ".js": "text/javascript", ".css": "text/css" };

export class Judge extends Hearing {
  /** by id: what server must have, as of last look: { id, owner, title, description, type, updated, versions: [{ hash, text, by }] }, newest first */
  snippets = new Map();
  /** by hash */
  texts = new Map();
  /** by cursor: place in list, or versions that follow */
  #cursors = new Map();
  /** by address and tag: what came with it */
  #tags = new Map();
  /** by user's id, from command line */
  admins = new Set();

  constructor(w, options) {
    super(w, options);
    if (this.mayLackKeys) this.expect("Could not fetch keys", "Authentication failed", "401 ");
  }

  /** What database holds before server runs. */
  learn() {
    const rows = JSON.parse(this.w.psql(`SELECT coalesce(json_agg(row_to_json(r)), '[]') FROM (
      SELECT r.*, (SELECT json_agg(json_build_object('hash', h.target_hash, 'text', c.content, 'by', h.editor_id, 'at', h.changed_at) ORDER BY h.changed_at DESC, h.id DESC)
        FROM pointer_history h JOIN content_blocks c ON c.hash_id = h.target_hash WHERE h.route_id = r.id) AS versions FROM routes r) r`));
    for (const { id, owner_id, title, description, content_type, versions } of rows) {
      for (const { hash, text } of versions) this.#isText(hash, text);
      this.snippets.set(id, { id, owner: owner_id, title: title ?? "", description: description ?? "", type: content_type, updated: micros(versions[0].at), versions });
    }
  }

  #caller(request) {
    if (this.isOpen) return { id: NOBODY, isAdmin: true };
    const claims = this.claims(request);
    return claims && { id: claims.sub, email: claims.email, isAdmin: this.admins.has(claims.sub) };
  }

  made = (op, got) => op.kind === "new" && { id: got.id };

  /** Snippets as they must be now, but for `mine`. Not sure if a change was not answered, or order of two is not known. */
  #now(mine) {
    const now = new Map(this.snippets);
    let isSure = true, end = 0;
    for (const op of this.ops.filter((op) => op !== mine).sort((a, b) => a.start - b.start)) {
      if (!op.ok || op.isUnknown || end > op.start) isSure = false;
      end = Math.max(end, op.end);
      if (op.id && (op.kind === "new" || now.has(op.id))) now.set(op.id, this.#after(now.get(op.id), op));
    }
    return { now, isSure };
  }

  /** Snippet once `op` is made. */
  #after(before, op) {
    const { id, kind, by, change, start: began } = op;
    const hash = op.hash ?? [...this.texts].find(([, text]) => text === op.text)?.[0];
    if (kind === "new") return { id, owner: by, ...EMPTY, ...change, began, versions: [{ hash, text: op.text, by }] };
    const after = { ...before, ...change };
    if (op.text === undefined || op.text === before.versions[0].text) return after;
    return { ...after, began, versions: [{ hash, text: op.text, by }, ...before.versions] };
  }

  /** What docs say to a request: which statuses, what is in answer, what changes. */
  rule(request) {
    const { method, path, sent } = request;
    const { now: snippets, isSure } = this.#now(request.op);
    request.isUnsure = !isSure;
    const { pathname, searchParams: asked } = new URL(path, "http://x");
    const ok = (check, change) => ({ statuses: [200], check, change });
    const no = (...statuses) => ({ statuses });
    if (!pathname.startsWith("/api/")) return { statuses: [200, 304] };
    if (pathname === "/api/auth-info") return ok((got) => assert.equal(got.data_plane_url, this.w.env.DATA_PLANE_PUBLIC_URL ?? null));
    const me = this.#caller(request);
    if (!me) return no(401);
    if (pathname === "/api/me") return ok((got) => assert.deepEqual(got, { user_id: me.id, ...(me.email && { email: me.email }), is_admin: me.isAdmin }));
    const [, id, what, hash] = pathname.slice(5).split("/");
    if (asked.has("limit") && !/^\d+$/.test(asked.get("limit"))) return no(400);

    if (!id) {
      if (method === "GET") {
        const q = asked.get("q")?.trim(), owner = asked.get("owner_id");
        if (bytes(q) > 1024 || q?.includes("\0")) return no(400);
        const fits = (s) => (me.isAdmin || s.owner === me.id) && (owner === null || s.owner === owner) && (!q || s.title.toLowerCase().includes(q.toLowerCase()) || s.id.includes(q));
        return ok((got) => this.#isPage(got, asked, [...snippets.values()].filter(fits)));
      }
      const change = this.#change(sent);
      if (!change || typeof sent.content !== "string") return no(400);
      return { statuses: [201], change: { kind: "new", by: me.id, text: sent.content, change }, check: (got) => this.#isSnippet(got, { id: got.id, owner: me.id, ...EMPTY, ...change }) };
    }

    if (!ID.test(id) || (hash && !ID.test(hash)) || (what === "restore" && !ID.test(sent?.target_hash))) return no(400);
    const snippet = snippets.get(id) ?? (isSure ? undefined : { id, owner: me.id, versions: [] });
    if (!snippet) return no(404);
    if (snippet.owner !== me.id && !me.isAdmin) return no(403);
    if (what === "versions") {
      const known = snippet.versions.find((v) => v.hash === hash), fresh = snippet.versions.filter((v) => !v.hash);
      const statuses = known ? [200] : fresh.length ? [200, 404] : [404];
      return { statuses, check: (got) => assert.ok(got.target_hash === hash && (known ? [known] : fresh).some((v) => v.text === got.content), JSON.stringify(got).slice(0, 200)) };
    }
    if (what === "history") return ok((got) => this.#areVersions(got.history, got.next_cursor, asked, snippet));
    if (what === "restore") {
      const hash = sent.target_hash, version = snippet.versions.find((v) => v.hash === hash);
      const change = { kind: "restore", id, by: me.id, text: version?.text, hash };
      if (version) return ok((got) => this.#isSnippet(got, snippet), change);
      // may be one since last look, and its text is learned with next one
      return isSure && snippet.versions.every((v) => v.hash) ? no(400) : { statuses: [200, 400], change: { ...change, isUnknown: true } };
    }
    if (method === "GET")
      return ok((got) => {
        this.#isSnippet(got, snippet);
        assert.equal(got.history_count, snippet.versions.length);
        this.#areVersions(got.history, got.history_next_cursor, asked, snippet);
      });
    const change = this.#change(sent);
    if (!change || (sent.content === undefined && !Object.keys(change).length)) return no(400);
    return ok((got) => this.#isSnippet(got, { ...snippet, ...change }), { kind: "edit", id, by: me.id, text: sent.content, change });
  }

  /** What a request makes of title, description and type. Undefined: server must refuse it. */
  #change(sent) {
    if (typeof sent !== "object" || !sent) return undefined;
    const { content, title, description, content_type: type } = sent;
    const change = {};
    if (title != null) change.title = title.trim();
    if (description != null) change.description = description.trim();
    if (type != null) change.type = type.trim() || PLAIN_TEXT;
    const isWrong = bytes(change.title) > 1024 || bytes(change.type) > 1024 || bytes(change.description) > 16_384 || bytes(content) > 8 << 20 || [content, title, description, type].some((text) => text?.includes("\0")) || /[^\t -~]/.test(change.type ?? "");
    return isWrong ? undefined : change;
  }

  #isSnippet(got, { id, owner, title, description, type }) {
    assert.deepEqual([got.id, got.owner_id, got.title ?? "", got.description ?? "", got.content_type], [id, owner, title, description, type]);
  }

  #isPage(got, asked, all) {
    const limit = Math.min(50, Math.max(1, Number(asked.get("limit") ?? 50)));
    let after = this.#cursors.get(asked.get("cursor"));
    // time of a version that was new then is known by now, unless there is a newer one
    if (after?.began) after = all.find((s) => s.id === after.id && s.versions.length === after.versions.length);
    if (asked.get("cursor") && !after) return;
    const left = all.sort(newestFirst).filter((s) => !after || newestFirst(after, s) < 0);
    assert.deepEqual(got.snippets.map((s) => s.id), left.slice(0, limit).map((s) => s.id));
    got.snippets.forEach((s, i) => this.#isSnippet(s, left[i]));
    assert.equal(Boolean(got.next_cursor), left.length > limit);
    if (got.next_cursor) this.#cursors.set(got.next_cursor, { ...left[limit - 1] });
  }

  /** Newest first, numbered from first one on, as they were when first page was asked for. */
  #areVersions(got, next, asked, { versions }) {
    const limit = Math.min(50, Math.max(1, Number(asked.get("limit") ?? 50)));
    const cursor = asked.get("cursor"), left = cursor ? this.#cursors.get(cursor) : versions.map((v, i) => ({ ...v, number: versions.length - i }));
    if (!left) return;
    assert.deepEqual(got.map((v) => [v.version_number, v.editor_id, v.is_current]), left.slice(0, limit).map((v) => [v.number, v.by, !cursor && v === left[0]]));
    got.forEach((v, i) => left[i].hash && assert.equal(v.target_hash, left[i].hash));
    assert.equal(Boolean(next), left.length > limit);
    if (next) this.#cursors.set(next, left.slice(limit));
  }

  /** Hash names its text, and nothing else has that name. */
  #isText(hash, text) {
    const known = this.texts.get(hash);
    if (known !== undefined && known !== text) this.odd.push(`${hash} was ${JSON.stringify(known.slice(0, 80))}, and is ${JSON.stringify(text.slice(0, 80))}`);
    if (known === undefined && [...this.texts.values()].includes(text)) this.odd.push(`two hashes for ${JSON.stringify(text.slice(0, 80))}`);
    this.texts.set(hash, text);
  }

  async see() {
    const list = [], versions = new Map();
    for (let cursor = ""; cursor !== undefined; ) {
      const page = await this.get(`snippets?limit=50${cursor}`);
      list.push(...page.snippets);
      cursor = page.next_cursor ? `&cursor=${page.next_cursor}` : undefined;
    }
    const changed = new Set(this.ops.map((op) => op.id));
    for (const { id } of list) {
      if (this.snippets.has(id) && !changed.has(id)) continue;
      const { history, history_count, history_next_cursor: first } = await this.get(`snippets/${id}`);
      for (let cursor = first; cursor; ) {
        const page = await this.get(`snippets/${id}/history?cursor=${cursor}`);
        history.push(...page.history);
        cursor = page.next_cursor;
      }
      for (const { target_hash: hash } of history) if (!this.texts.has(hash)) this.#isText(hash, (await this.get(`snippets/${id}/versions/${hash}`)).content);
      versions.set(id, { count: history_count, history });
    }
    return { list, versions };
  }

  async compare({ list, versions }, ops) {
    const known = new Set(list.map((s) => s.id));
    for (const op of ops) if (op.isUnknown) Object.assign(op, { text: this.texts.get(op.hash), isUnknown: false });
    for (const id of this.snippets.keys()) if (!known.has(id)) this.odd.push(`${id} is gone`);
    for (const op of ops) if (op.kind === "new" && op.ok && !known.has(op.id)) this.odd.push(`${op.id} was created and is not there`);
    const now = new Map();
    for (const [i, got] of list.entries()) {
      if (i && newestFirst({ ...list[i - 1], updated: micros(list[i - 1].updated_at) }, { ...got, updated: micros(got.updated_at) }) > 0) this.odd.push(`${got.id} is in the wrong place of the list`);
      now.set(got.id, this.#explain(got, versions.get(got.id), ops));
    }
    this.snippets = now;
    for (const id of new Set(ops.map((op) => op.id))) {
      if (!known.has(id)) continue;
      // each worker of data plane has copies of its own
      for (let i = 0; i < 4; i++) await this.read(id);
      await this.read(now.get(id).versions[0].hash);
    }
  }

  /** Every step from what snippet was to what it is needs a request, in an order that could have been. */
  #explain(got, seen, ops) {
    const { id } = got;
    const odd = (what) => this.odd.push(`${id.slice(0, 8)} ${what}`);
    let base = this.snippets.get(id);
    const history = seen?.history.map((v) => ({ hash: v.target_hash, text: this.texts.get(v.target_hash), by: v.editor_id }));
    const mine = ops.filter((op) => op.id === id || (op.kind === "new" && !op.ok && op.text === history?.at(-1).text && op.by === got.owner_id));
    if (seen) {
      seen.history.forEach((v, i) => v.version_number !== seen.count - i && odd(`has version ${v.version_number} in place of ${seen.count - i}`));
      if (seen.count !== history.length) odd(`has ${seen.count} versions, and shows ${history.length}`);
      if (micros(seen.history[0].changed_at) !== micros(got.updated_at)) odd("was changed at another time than its newest version");
    }
    const snippet = { id, owner: got.owner_id, title: got.title ?? "", description: got.description ?? "", type: got.content_type, updated: micros(got.updated_at) };
    if (!base) {
      // of several that nobody was told of, one that fits best
      const fits = (op) => FIELDS.filter((field) => ({ ...EMPTY, ...op.change })[field] === snippet[field]).length;
      const [made] = mine.filter((op) => op.kind === "new" && op.by === got.owner_id && op.text === history.at(-1).text).sort((a, b) => fits(b) - fits(a));
      if (!made) odd(`is there, and nobody asked for it: ${JSON.stringify(got)}`);
      if (Math.abs(micros(seen.history.at(-1).changed_at) / 1000 - Date.now()) > 120_000) odd("says it was created at another time");
      base = { id, owner: made?.by, ...EMPTY, ...made?.change, versions: history.slice(-1) };
    }
    snippet.versions = history ?? base.versions;
    if (snippet.owner !== base.owner) odd(`belongs to ${snippet.owner}, not ${base.owner}`);

    for (const field of FIELDS) {
      const values = [{ value: base[field], start: -1, end: -1 }, ...mine.filter((op) => op.kind === "edit" && op.change[field] !== undefined).map((op) => ({ ...op, value: op.change[field] }))];
      if (!values.filter((a) => !values.some((b) => b.ok && b.start > a.end)).some(({ value }) => value === snippet[field])) odd(`has ${field} ${JSON.stringify(snippet[field])}, and nobody asked for it`);
    }

    const added = snippet.versions.slice(0, snippet.versions.length - base.versions.length).reverse();
    base.versions.forEach((v, i) => {
      const is = snippet.versions[added.length + i];
      if (is?.text !== v.text || is.by !== v.by || (v.hash && is.hash !== v.hash)) odd(`has another past at version ${base.versions.length - i}`);
    });
    const left = new Set(mine.filter((op) => op.kind !== "new" && op.text !== undefined));
    const steps = new Set([base.versions[0].text, ...added.map((v) => v.text)]);
    let last;
    for (const version of added) {
      const op = [...left].find((each) => each.text === version.text && each.by === version.by && !(last && each.end < last.start));
      if (!op) odd(`has a version of ${version.by} that nobody asked for then: ${JSON.stringify(version.text?.slice(0, 80))}`);
      left.delete(op);
      last = op;
    }
    // text that was there already = no version
    for (const op of left) if (op.ok && !steps.has(op.text)) odd(`never was ${JSON.stringify(op.text.slice(0, 80))}, though someone was told so`);
    return snippet;
  }

  /** A client gets a text. `file`: name after id. `tag`: what it has already. */
  async read(id, { query = "", file = "", tag, method = "GET", headers = {} } = {}) {
    while (this.isKilled) await delay(5);
    const path = `/${id}${file && `/${file}`}${query && `?${query}`}`;
    const told = await this.reads(path, { method, headers: { ...headers, ...(tag && { "if-none-match": tag }) } });
    this.heard(path, { ...told, method, tag });
    return told;
  }

  /** What a client was told must have been true at some moment of its request. */
  heard(path, { status, headers = {}, body, start, end, method = "GET", tag }) {
    if (status === undefined) return;
    const odd = (what) => this.odd.push(`${method} ${path.slice(0, 120)}: ${what}`);
    for (const [name, value] of Object.entries({ "x-content-type-options": "nosniff", "referrer-policy": "no-referrer", "content-security-policy": "default-src 'none'; sandbox" })) if (headers[name] !== value) odd(`no ${name}`);
    const [address, query = ""] = path.split(/\?(.*)/s), [, id, file] = address.split("/");
    const base = this.snippets.get(id), ops = this.ops.filter((op) => op.id === id && op.start <= end);
    if (ops.some((op) => op.isUnknown)) return;
    const possible = (first, value) => {
      const all = [...(first === undefined ? [] : [{ value: first, start: -1, end: -1 }]), ...ops.map((op) => ({ ...op, value: value(op) })).filter((op) => op.value !== undefined)];
      return all.filter((a) => !all.some((b) => b.ok && b.start > a.end && b.end < start)).map((op) => op.value);
    };
    const isVersion = this.texts.has(id);
    const texts = isVersion ? [this.texts.get(id)] : possible(base?.versions[0].text, (op) => op.text);
    const isNew = !isVersion && !base && !ops.some((op) => op.kind === "new" && op.ok && op.end < start);
    if (status === 404) return void (isNew || odd("404 for what is there"));
    if (status === 500 && this.mayFail) return;
    if (status !== 200 && status !== 304) return void odd(`${status}`);

    const named = file && TYPES[extname(decodeURIComponent(file)).toLowerCase()];
    const stored = isVersion ? [PLAIN_TEXT] : possible(base?.type, (op) => (op.kind === "new" ? (op.change.type ?? PLAIN_TEXT) : op.change?.type));
    const types = named ? [named] : stored;
    if (headers["cache-control"] !== (isVersion ? "public, max-age=31536000, immutable" : "no-cache")) odd(`may be kept: ${headers["cache-control"]}`);
    const seen = `${path} ${headers.etag}`;
    if (status === 304) {
      // that tag came with a text and a type that are still right
      const had = this.#tags.get(seen);
      if (!tag?.includes(headers.etag) || (had && !(types.includes(had.type) && texts.some((text) => render(text, query) === had.body)))) odd(`304, though ${tag} is not what it is now`);
      return;
    }
    const had = this.#tags.get(`${path} ${tag}`);
    if (had && texts.length === 1 && stored.length === 1 && had.body === render(texts[0], query) && had.stored === stored[0]) odd("200 for one who has it already");
    const lengths = texts.map((text) => bytes(render(text, query)));
    if (!lengths.includes(Number(headers["content-length"]))) odd(`${headers["content-length"]} bytes, not ${lengths}`);
    if (method === "HEAD") return void (body && odd("HEAD with a body"));
    if (!texts.some((text) => render(text, query) === body)) odd(`${JSON.stringify(body.slice(0, 200))}, which was not true then. True: ${texts.map((text) => JSON.stringify(render(text, query).slice(0, 200))).join(" or ")}`);
    const type = headers["content-type"];
    if (!types.includes(type)) odd(`type ${type}, not ${types.join(" or ")}`);
    if (!/^"[\w-]+"$/.test(headers.etag)) odd(`tag ${headers.etag}`);
    const before = this.#tags.get(seen);
    if (before && (before.body !== body || before.type !== type)) odd(`same tag for two answers: ${headers.etag}`);
    this.#tags.set(seen, { body, type, stored: stored.length === 1 && stored[0] });
  }
}
