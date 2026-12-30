# Tests

Every test starts from what somebody relies on, and asks for evidence that comes from somewhere else than the code under test.

| Target | What it covers | How it runs |
|---|---|---|
| `e2e/` | People with browsers, machines that fetch texts, the identity provider and the command line, against the program as it is released | `node --test` |
| Unit tests in `src/` | Ids, placeholders, settings, tokens, the cache, and the data plane over real sockets: HTTP framing, pipelining, refusals, shutdown | `cargo test` |
| `acceptance` | Both planes over HTTP with a real database: values and limits, who may do what, versions, invalidation, and how often each request asks the database | `cargo test --all-features` |
| `upgrade` | A database from before migrations: same schema as a new one afterwards, and nothing lost | `cargo test --all-features` |
| `performance_harness` | Peak load, then a flood of forged ids beside writes, against thresholds; CPU flamegraphs | Ignored; see the Performance workflow |
| `benches/data_plane` | CPU time per request of the data plane, beside the least that any server needs | `cargo bench` |

The tests need PostgreSQL 16 or later. `DATABASE_URL` names any database whose user may create others: each test that stores something gets a database of its own, which is dropped afterwards. `cargo test` keeps it when the test fails. The server below keeps its data in memory, so no test waits for the disk.

```bash
docker run -d --name serval-test-db -p 127.0.0.1:5432:5432 --tmpfs /memory -e PGDATA=/memory \
  -e POSTGRES_PASSWORD=postgres postgres:18-alpine
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
cargo test --all-features
```

## End-to-end tests

They start the server and, around it, everything that it has in a deployment: a proxy that signs people in as Cloudflare Access does or an OpenID Connect provider, browsers of several people, and machines that fetch texts with and without a cache of their own. All of it runs on one machine with Node.js and `psql`, and needs no internet. People use Chromium or Firefox on a computer, or WebKit, the engine of Safari, on an iPhone's screen.

A judge decides what is right. It hears every request that a browser sends and every answer, keeps its own record of all snippets and versions from the rules in `docs/`, and never looks into the server's code. Whoever made a change is no witness of it, so after each change the judge asks the server for all snippets as another admin, and fetches the changed text on the public port. When a flow ends, the server is stopped and started again, and everything has to be as before.

| File | What it plays |
|---|---|
| `snippets` | Create, copy, fetch, edit, restore, search; texts of all kinds and lengths; mistakes; lists and histories of many pages |
| `people` | Sign-in with a provider and at a proxy, its end during work, members, admins, promotion |
| `provider` | A provider that is away when Serval starts, and that changes its key |
| `caches` | A CDN between Serval and its readers, and clients that send their tags back |
| `outages` | Answers that get lost, a database that goes away, a server that is killed |
| `races` | Readers while texts change, one text saved by many at once, one person at two devices |
| `doors` | Forged and outdated tokens, ids that Serval did not make, what anyone may ask, bytes that are no request |
| `page` | Files of the dashboard: compression, and how long browsers and proxies may keep them |
| `cli` | Every command |
| `random` | People who press and type at random, all at once, while answers get lost, the database goes away and the server is killed |

```bash
cargo build --release
(cd e2e && npm ci && npx playwright-core install chromium firefox webkit)
node --test 'e2e/*.test.mjs'
```

`SERVAL` names another binary, `ENGINE` another browser (`firefox` or `webkit`), and `CHROME` another Chromium. A test that fails prints every request and what each open tab shows, and leaves pictures of them in `e2e/failed/`. Random use takes 40 seconds and prints its seed: `SEED=<number> SECONDS=600 node --test e2e/random.test.mjs` makes the same choices again, for longer. `LAG=300` makes every request and every answer up to 0.3 s late, which shows a test that depends on timing.

## CI

- Every pull request runs the unit, acceptance and upgrade tests on PostgreSQL 16, the oldest version that Serval supports. It also builds the image, starts it as the README does, and runs the end-to-end tests in all three browsers with the binary from it, on PostgreSQL 18.
- On `main`, the same checks run on the image that is then published.
- The Performance workflow runs the performance harness and the flamegraphs every night, and on `main` after a change of the server or its tests.
