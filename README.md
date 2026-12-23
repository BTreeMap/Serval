# Serval

A self-hosted service that stores text snippets and serves each one from its own URL, filling `{{placeholders}}` from the query string.

Many tools read their configuration from a URL. Serval gives every snippet an unguessable URL that any HTTP client can fetch with a plain `GET`. You can edit the snippet later and the URL stays the same. Every version is kept, and you can bring any of them back.

## What you get

- A URL per snippet that survives edits. The next request after an edit returns the new content.
- Placeholders. `{{port}}` in a snippet becomes `8080` when the request ends in `?port=8080`. A placeholder the request does not fill is left as written.
- Full history. Serval never deletes a version. You can read any earlier one and restore it.
- A permanent URL for each version, for when a client must keep getting exactly the same bytes.
- A dashboard for writing and editing snippets, built into the server.
- Sign-in through any OpenID Connect provider or through Cloudflare Access.
- One Docker image and PostgreSQL.

## Try it

You need Docker.

```bash
export SERVAL_SERVER_SECRET="$(openssl rand -base64 48)"
docker compose --profile app up -d
```

The dashboard is at `http://localhost:8080`. Snippets are served from `http://localhost:3000`.

The compose file is for trying Serval on your own machine. It runs without sign-in and publishes the database port. For a real deployment, run the image with the settings under [Configuration](#configuration) and put both ports behind HTTPS.

## Use it

The dashboard covers everything below. The same operations are available as a JSON API on port 8080.

```bash
# Create a snippet. The response carries its id.
curl -s -X POST http://localhost:8080/api/snippets \
  -H 'content-type: application/json' \
  -d '{"content":"Hello {{name}} on {{port}}"}'

# Fetch it, filling the placeholders.
curl 'http://localhost:3000/<id>?name=world&port=8080'
# Hello world on 8080

# Publish a new version. The next fetch returns it.
curl -s -X PATCH http://localhost:8080/api/snippets/<id> \
  -H 'content-type: application/json' \
  -d '{"content":"Goodbye {{name}}"}'

# Read the snippet and its newest versions.
curl -s http://localhost:8080/api/snippets/<id>

# Restore an earlier version by the target_hash shown in its history.
curl -s -X POST http://localhost:8080/api/snippets/<id>/restore \
  -H 'content-type: application/json' \
  -d '{"target_hash":"<hash>"}'
```

A snippet also has a title, a description and a content type. Set them with `title`, `description` and `content_type` in the same `POST` and `PATCH` bodies. Changing them does not create a version.

To choose the content type per request, add a file name to the URL: `http://localhost:3000/<id>/config.yaml` is served as YAML. The name is yours to pick; only its extension matters.

A `target_hash` is itself a valid id. `http://localhost:3000/<hash>` serves that one version for good, whatever happens to the snippet afterwards.

Placeholder names use letters, digits and underscores. Values are URL-decoded and inserted as they are. When the query repeats a name, the last value is used.

Lists come in pages of at most 50. Each response carries a `next_cursor`; pass it back as `?cursor=` to get the next page. `GET /api/snippets` lists your snippets, most recently changed first. `GET /api/snippets/<id>/history` pages through older versions.

A request body can be up to 2 MiB.

## Configuration

Serval reads its settings from the environment, and from a `.env` file in the working directory if there is one. [.env.example](.env.example) is a starting point.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | PostgreSQL 16 or later |
| `SERVAL_SERVER_SECRET` | required | At least 32 characters. Every snippet URL depends on it |
| `AUTH_MODE` | `none` | `none`, `oauth` or `cloudflare`. See [Sign-in](#sign-in) |
| `DATA_PLANE_PUBLIC_URL` | none | Public address of port 3000, such as `https://cdn.example.com`. The dashboard uses it for the links it copies |
| `CONTROL_PLANE_ADDR` | `[::]:8080` | Where the dashboard and API listen. `[::]` is every interface, over IPv4 and IPv6; `127.0.0.1:8080` keeps them on this machine |
| `DATA_PLANE_ADDR` | `[::]:3000` | Where snippets are served |
| `DATABASE_MAX_CONNECTIONS` | `16` | Connections per pool. Serval opens two pools |
| `CACHE_BYTE_BUDGET` | `33554432` | Memory for cached snippets, in bytes. Snippets served moments ago can keep up to an eighth more in use |
| `RUST_LOG` | `info` | Log level |

Choose `SERVAL_SERVER_SECRET` once and keep it. Changing it turns every existing URL into a 404, and Serval has no tool to re-sign them.

Without `DATA_PLANE_PUBLIC_URL`, the dashboard assumes snippets are served from port 3000 on its own host. Set it whenever the two ports are published under different names.

## Sign-in

Port 8080 decides who may create and edit snippets. It has three modes.

With `AUTH_MODE=none`, there is no sign-in. Every request acts as one administrator. Use it only where nobody else can reach port 8080.

With `AUTH_MODE=oauth`, the dashboard signs you in with your OpenID Connect provider, using the authorization code flow with PKCE. Register Serval there as a public client whose redirect URI is `https://<dashboard host>/auth/callback`. API clients send `Authorization: Bearer <token>`. Serval accepts a token that is signed by a key from the provider's key set, names the configured issuer and audience, and has not expired. It reads RSA keys from the key set and skips elliptic-curve keys.

| Variable | Default | Meaning |
|---|---|---|
| `OAUTH_ISSUER` | required | Issuer URL, exactly as it appears in tokens |
| `OAUTH_AUDIENCE` | required | Audience that tokens must carry |
| `OAUTH_JWKS_URL` | required | Where the provider publishes its signing keys |
| `OAUTH_CLIENT_ID` | required | Client id the dashboard signs in with |
| `OAUTH_REDIRECT_URI` | required | `https://<dashboard host>/auth/callback` |
| `OAUTH_SCOPES` | `openid profile email` | Scopes the dashboard asks for |
| `OAUTH_JWKS_CACHE_TTL_SECS` | `300` | How long signing keys are cached. At least 60 |

With `AUTH_MODE=cloudflare`, put port 8080 behind a Cloudflare Access application. Cloudflare signs each visitor in and adds a signed header to every request, which Serval checks against your team's keys. There is no sign-in screen.

In both of these modes, the dashboard shows the email address in your token. Serval identifies you by the token's subject alone and never stores the email.

| Variable | Default | Meaning |
|---|---|---|
| `CLOUDFLARE_TEAM_DOMAIN` | required | `https://<team>.cloudflareaccess.com` |
| `CLOUDFLARE_AUDIENCE` | required | The Access application's AUD tag |
| `CLOUDFLARE_CERTS_CACHE_TTL_SECS` | `86400` | How long Cloudflare's keys are cached. At least 3600 |

In both modes a user is the token's `sub` value. You see and edit your own snippets. An administrator can also read and edit anyone's snippet by its id. The administrator role is kept in Serval's database and is never taken from a token:

```bash
serval admin promote <user-id>
serval admin demote <user-id>
serval admin list
```

With Docker, run the same commands as `docker compose run --rm serval admin list`.

## How it works

Our goal is to answer a request for a snippet from memory, and never with content older than the last edit. The design has four parts.

1. Content is stored once. Each version's text is saved under the BLAKE3 hash of its bytes. A snippet is a pointer to one of these blocks, and an edit saves a new block, moves the pointer and adds a line to the snippet's history. Blocks and history lines are never changed or removed.
2. Ids are signed. An id is 64 characters: 32 bytes that name the snippet or the version, followed by a 16-byte keyed BLAKE3 tag made with `SERVAL_SERVER_SECRET`. Port 3000 checks the tag first. A request with a made-up id gets a 404 without a cache lookup or a database query.
3. Reads come from an in-memory cache that has no expiry time. An entry leaves it only when the snippet is edited or when the cache is over its byte budget. The edit and the cache are in the same process, so the entry is gone before the edit returns.
4. Caches in front of Serval stay correct too. A snippet URL is served with `Cache-Control: no-cache` and a strong `ETag`, so a CDN checks back on every request and usually gets a short 304. A version URL never changes, and is served as immutable for one year.

Port 3000 reads the database through connections that PostgreSQL holds to read-only transactions.

## Limits

We assume that anyone who holds a snippet URL may read the snippet. Port 3000 has no sign-in. Treat the URL as the secret, and do not store anything in a snippet that the URL's holders should not see.

- Query values are inserted without escaping. Every response from port 3000 tells browsers not to guess the content type, not to run or embed anything in it, and not to send the URL as a referrer.
- There is no delete. A snippet and its versions stay in the database, and their URLs keep working.
- Run one instance. A second instance would go on serving its cached copy after an edit made through the first.
- Snippets are UTF-8 text.
- A request can have at most 16 KB, URL and headers together. Serval copies a value into every placeholder that names it, so a snippet that repeats one placeholder 1,000 times can return about 16 MB. The dashboard shows a note from 64 repeats on, and the choice stays yours.
- Port 3000 speaks HTTP/1.1 and answers `GET` and `HEAD`. It refuses request bodies, and it does not speak HTTP/2.

## Backups and upgrades

Back up the database and keep `SERVAL_SERVER_SECRET` with it. A restored database is only useful with the secret it was written under.

To upgrade, pull the new image and restart. The server brings the database schema up to date when it starts.

## Images

Images for `linux/amd64` and `linux/arm64` are published to `ghcr.io/btreemap/serval`. An image holds two files: the server as one statically linked binary, and the CA certificates it needs to fetch sign-in keys.

| Tag | Built from |
|---|---|
| `stable` | The newest release |
| `X.Y.Z`, `X.Y` | One release, such as `0.0.4` |
| `latest` | The newest commit on `main` that passed the checks |

The compose file uses `stable`. Set `SERVAL_IMAGE_TAG` to use another tag, or run `docker compose --profile build up --build` to build from your checkout. Each release also carries the Linux binaries from the images, which run on any distribution.

## Contributing

Build commands, code layout and the rules every change follows are in [AGENTS.md](AGENTS.md).

MIT licensed.
