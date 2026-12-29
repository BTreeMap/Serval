// Who gets through, asked at the server's own ports: no page and no proxy in between to be polite.
import assert from "node:assert/strict";
import net from "node:net";
import { test } from "node:test";
import { serval } from "./app.mjs";
import { path, tell } from "./world.mjs";

const ask = async (w, port, path, { headers, method = "GET", body } = {}) => {
  const r = await fetch(`http://127.0.0.1:${w.ports[port]}${path}`, { method, headers: { "content-type": "application/json", ...headers }, body: body && JSON.stringify(body), redirect: "manual" });
  return { status: r.status, headers: r.headers, text: await r.text() };
};

for (const mode of ["cloudflare", "oauth"]) {
  test(`tokens that nobody may use (${mode})`, (t) => path(t, serval({ mode }), async (w) => {
    const send = (token) => (mode === "oauth" ? { authorization: `Bearer ${token}` } : { "cf-access-jwt-assertion": token });
    const { provider } = w;
    const good = provider.token("root");
    const [, { id }] = await w.asks("root", "POST", "/api/snippets", { content: "text" });
    const at = `/api/snippets/${id}`, { history: [{ target_hash }] } = JSON.parse((await ask(w, "api", at, { headers: send(good) })).text);
    const asked = [
      ["GET", "/api/me"], ["GET", "/api/snippets"], ["GET", "/api/snippets?q=a"], ["POST", "/api/snippets", { content: "x" }],
      ["GET", at], ["PATCH", at, { content: "x" }], ["GET", `${at}/history`], ["GET", `${at}/versions/${target_hash}`], ["POST", `${at}/restore`, { target_hash }],
    ];
    w.judge.expect("Authentication failed");
    for (const [name, token] of Object.entries(provider.bad("root")))
      for (const [method, path, body] of asked) {
        const { status, text } = await ask(w, "api", path, { method, headers: token === undefined ? {} : send(token), body });
        assert.equal(status, 401, `${name}: ${method} ${path} ${text}`);
      }
    // unknown keys are no way to keep server or provider busy
    assert.ok(w.journal.filter((line) => /provider: GET .*(certs|keys)$/.test(line)).length <= 2);
    // other kind of sign-in opens nothing here
    const wrong = mode === "oauth" ? { "cf-access-jwt-assertion": good } : { authorization: `Bearer ${good}` };
    assert.equal((await ask(w, "api", "/api/me", { headers: wrong })).status, 401);
    const me = async (headers) => JSON.parse((await ask(w, "api", "/api/me", { headers })).text);
    for (const headers of [send(good), ...(mode === "oauth" ? [{ authorization: `bearer ${good}` }] : [])])
      assert.deepEqual(await me(headers), { user_id: provider.people.get("root").sub, email: "root@example.org", is_admin: true });
    // nothing that provider says makes an admin
    for (const claims of [{ is_admin: true }, { roles: ["admin"] }, { role: "admin" }, { aud: ["another", provider.audience] }])
      assert.equal((await me(send(provider.token("ann", claims)))).is_admin, false, JSON.stringify(claims));
  }));
}

test("ids that Serval did not make", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ text: "text" });
  await w.judge.rest();
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  for (let i = 0; i < id.length; i++) {
    const other = letters[(letters.indexOf(id[i]) + 1 + (i % 63)) % 64];
    assert.equal((await w.judge.read(id.slice(0, i) + other + id.slice(i + 1))).status, 404);
  }
  for (const near of [`${id}A`, id.slice(1), `${id}==`, id.toLowerCase(), `%${id.charCodeAt(0).toString(16)}${id.slice(1)}`, "", "favicon.ico", "api/snippets", `api/snippets/${id}`, `${id}/`, `${id}/a/b`, `/${id}`]) {
    const { status, headers } = await ask(w, "public", `/${near}`);
    assert.equal(status, 404, near);
    assert.equal(headers.get("content-security-policy"), "default-src 'none'; sandbox");
  }
  for (const method of ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"]) assert.equal((await ask(w, "public", `/${id}`, { method })).status, 405, method);
  assert.equal((await w.judge.read(id)).body, "text");
}));

test("what anyone may ask of the control plane", (t) => path(t, serval({ mode: "oauth" }), async (w) => {
  const { status, text } = await ask(w, "api", "/api/auth-info");
  assert.equal(status, 200);
  assert.deepEqual(JSON.parse(text), {
    mode: "oauth", data_plane_url: "http://text.example.com",
    oauth: { issuer_url: w.provider.issuer, client_id: w.provider.audience, scopes: "openid profile email", redirect_uri: w.provider.redirect },
  });
}));

test("requests that nobody would send", (t) => path(t, serval(), async (w) => {
  const headers = { "cf-access-jwt-assertion": w.provider.token("ann") };
  const [, { id }] = await w.asks("ann", "POST", "/api/snippets", { content: "text" });
  const cases = [
    ["GET", "/api/snippets?limit=many", 400], ["GET", "/api/snippets?limit=-1", 400], ["GET", "/api/snippets?cursor=mine", 400], ["GET", `/api/snippets?q=${"x".repeat(1025)}`, 400],
    ["GET", "/api/snippets/short", 400], ["GET", `/api/snippets/${"A".repeat(64)}`, 404], ["GET", `/api/snippets/${id}/versions/${"A".repeat(64)}`, 404],
    ["POST", "/api/snippets", 400, {}], ["POST", "/api/snippets", 400, { content: 1 }], ["POST", "/api/snippets", 400, { content: "x", title: "x".repeat(1025) }], ["POST", "/api/snippets", 400, { content: "x", content_type: "text/\u0001" }],
    ["PATCH", `/api/snippets/${id}`, 400, {}], ["PATCH", `/api/snippets/${id}`, 400, { content: "saved?", title: "x".repeat(1025) }], ["POST", `/api/snippets/${id}/restore`, 400, { target_hash: "A".repeat(64) }],
    ["POST", "/api/snippets", 400, { content: "x".repeat(8 * 1024 * 1024 + 1) }], ["POST", "/api/snippets", 413, { content: "x".repeat(16 * 1024 * 1024) }],
    ["DELETE", `/api/snippets/${id}`, 405], ["GET", "/api/none", 404],
  ];
  for (const [method, path, expected, body] of cases) {
    const { status, headers: got, text } = await ask(w, "api", path, { method, headers, body });
    const what = `${method} ${path.slice(0, 60)} ${JSON.stringify(body)?.slice(0, 40)}`;
    assert.equal(status, expected, `${what}: ${text}`);
    if (status !== 405) assert.ok(got.get("content-type") === "application/json" && JSON.parse(text).error, `${what}: ${text}`);
  }
  // body that does not say what it is: a form on another site could send it
  assert.equal((await ask(w, "api", "/api/snippets", { method: "POST", headers: { ...headers, "content-type": "text/plain" }, body: { content: "x" } })).status, 400);
  // refused edit saved nothing
  assert.equal((await w.judge.reads(`/${id}`)).body, "text");
}));

test("bytes that are no request", (t) => path(t, serval(), async (w) => {
  const ann = await w.person("ann");
  await ann.open();
  const id = await ann.creates({ text: "text" });
  await w.judge.rest();
  for (const bytes of ["\0\x01\x02", "GET", `GET /${id}`, `GET /${id} HTTP/9.9\r\n\r\n`, "\r\n\r\n\r\n", "\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03", "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"])
    for (const port of Object.values(w.ports)) assert.doesNotMatch(await tell(port, bytes), /^HTTP\/1.1 (2|3|5)/, JSON.stringify(bytes.slice(0, 30)));
  for (const head of [`x: ${"x".repeat(16_384)}`, Array.from({ length: 65 }, (_, i) => `x-${i}: 1`).join("\r\n")]) assert.match(await tell(w.ports.public, `GET /${id} HTTP/1.1\r\n${head}\r\n\r\n`), /^HTTP\/1.1 431/);
  assert.match(await tell(w.ports.public, `GET /${id} HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\ntext`), /^HTTP\/1.1 400/);
  // two requests that a proxy in front may take for one: second must not be answered as if somebody had asked for it
  const smuggled = await tell(w.ports.public, `GET /${id} HTTP/1.1\r\nHost: x\r\nContent-Length: 40\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /${id} HTTP/1.1\r\nHost: y\r\n\r\n`);
  assert.equal(smuggled.match(/^HTTP\/1.1 /gm).length, 1);
  assert.match(smuggled, /^HTTP\/1.1 400/);
  // many requests at once on one line: as many answers, in order
  const many = await tell(w.ports.public, Array.from({ length: 40 }, (_, i) => `GET /${i % 2 ? id : "none"} HTTP/1.1\r\nHost: x\r\n\r\n`).join(""));
  assert.deepEqual([...many.matchAll(/HTTP\/1.1 (\d+)/g)].map(([, status]) => status), Array.from({ length: 40 }, (_, i) => (i % 2 ? "200" : "404")));
  // some never end what they began, and server must still be able to stop: judge has it do so
  for (const [port, begin] of [["api", `POST /api/snippets HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\ncf-access-jwt-assertion: ${w.provider.token("ann")}\r\nContent-Length: 100\r\n\r\n{`], ["public", `GET /${id} HTTP/1.1\r\nHost:`]]) {
    const line = net.connect(w.ports[port], "127.0.0.1").on("error", () => {});
    await new Promise((done) => line.write(begin, done));
  }
  assert.equal((await w.judge.read(id)).body, "text");
}));

test("a small text that fills into a long one", (t) => path(t, serval(), async (w) => {
  const [, { id }] = await w.asks("ann", "POST", "/api/snippets", { content: "{{v}}\n".repeat(20_000) });
  const v = "x".repeat(10_000), before = w.memory(), length = 20_000 * 10_001;
  const lines = Array.from({ length: 10 }, () => net.connect(w.ports.public, "127.0.0.1").on("error", () => {}));
  // nine take only its begin, one takes all 200 MB
  const [whole] = await Promise.all(lines.map(async (line, i) => {
    line.write(`GET /${id}?v=${v} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n`);
    let got = 0;
    for await (const part of line) {
      got += part.length;
      if (i > 0) break;
    }
    return got;
  }));
  assert.ok(whole > length && whole < length + 1000, `${whole} bytes`);
  assert.ok(w.memory() - before < 32, `${w.memory() - before} MiB more`);
}));
