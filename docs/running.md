# Running Serval

Sign-in, admins, caches, backups and settings, for whoever keeps a Serval server going. The [README](../README.md) covers the first start and what to set before others use it.

Port 8080 has the dashboard and the API, where snippets are written. Port 3000 only serves them.

## Sign-in

`AUTH_MODE` decides who may write.

| Mode | Use it when | Who a person is |
|---|---|---|
| `none` | You are trying Serval out, or nobody else can reach port 8080 | Everyone is one shared admin |
| `oauth` | You have an OpenID Connect provider | The `sub` claim of the token |
| `cloudflare` | Port 8080 is published through Cloudflare Access | The `sub` claim of the token |

Serval knows a person by `sub` alone. The dashboard shows you the email address in your own token, and Serval never stores it.

### OpenID Connect

```bash
AUTH_MODE=oauth
OAUTH_ISSUER=https://auth.example.com/realms/serval
OAUTH_AUDIENCE=serval
OAUTH_JWKS_URL=https://auth.example.com/realms/serval/protocol/openid-connect/certs
OAUTH_CLIENT_ID=serval
OAUTH_REDIRECT_URI=https://serval.example.com/auth/callback
```

Register Serval with your provider as a public client that uses the authorization code flow with PKCE. The dashboard sends you there to sign in. Serval accepts a token that is signed with one of the provider's keys, names this issuer and audience, and has not expired. The keys must be RSA: Serval skips elliptic-curve keys.

### Cloudflare Access

```bash
AUTH_MODE=cloudflare
CLOUDFLARE_TEAM_DOMAIN=https://your-team.cloudflareaccess.com
CLOUDFLARE_AUDIENCE=<Application Audience (AUD) tag>
```

Put port 8080 behind an Access application and copy its AUD tag. Cloudflare signs people in and adds a signed header to every request, which Serval checks against your team's keys. There is no other sign-in screen.

## Admins

People see and edit their own snippets. An admin can also open and edit anyone else's by its id. Serval keeps this role in its own database and never takes it from a token.

```bash
docker compose exec serval /serval admin promote <user-id>
docker compose exec serval /serval admin demote <user-id>
docker compose exec serval /serval admin list
```

## Caches

Serval answers from memory. An edit removes the old text from there before it returns, so the next request has the new one.

A CDN or a browser in between stays correct as well. A snippet's URL is sent with `Cache-Control: no-cache` and an `ETag`, so a cache asks Serval each time and usually gets a short "not modified". The URL of one exact version never changes, and caches may keep it for a year.

## Backups

The snippets are in the PostgreSQL database, and their URLs depend on `SERVAL_SERVER_SECRET`. Keep a copy of the `.env` file, and back up the database while the server runs:

```bash
docker compose exec -T postgres pg_dump -U serval -Fc serval > serval.dump
```

To restore the file:

```bash
docker compose stop serval
docker compose exec -T postgres pg_restore -U serval -d serval --clean --if-exists < serval.dump
docker compose start serval
```

## Good to know

- A URL holds a signature made with `SERVAL_SERVER_SECRET`. Serval checks it first, so a made-up URL gets a 404 without a look into memory or the database.
- Every response tells browsers not to guess its type, not to run or embed anything in it, and not to pass its URL on as a referrer.
- Port 3000 answers `GET` and `HEAD` over HTTP/1.1. It refuses requests with a body and requests of more than 16 KB, URL and headers together.
- A value is copied into every placeholder with its name. A snippet that repeats one placeholder 1,000 times can return about 16 MB, and the dashboard points it out from 64 repeats on.
- Port 3000 reads the database through connections that PostgreSQL keeps read-only.
- The image has two files: the server as one static binary, and the CA certificates it needs to fetch sign-in keys. Images are for `linux/amd64` and `linux/arm64`. Each [release](https://github.com/BTreeMap/Serval/releases) also has the binaries.

## Settings

Serval reads environment variables, and a `.env` file in its working directory if there is one. [.env.example](../.env.example) is a starting point for running it without Docker.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | PostgreSQL 16 or later |
| `SERVAL_SERVER_SECRET` | required | At least 32 characters. Every URL is signed with it, so choose it once |
| `DATA_PLANE_PUBLIC_URL` | none | How links begin in the dashboard, such as `https://text.example.com`. Without it, the dashboard assumes port 3000 on its own host |
| `CONTROL_PLANE_ADDR` | `[::]:8080` | Where the dashboard and the API listen. `[::]` is every interface, over IPv4 and IPv6; `127.0.0.1:8080` keeps them on this machine |
| `DATA_PLANE_ADDR` | `[::]:3000` | Where snippets are served |
| `DATABASE_MAX_CONNECTIONS` | `16` | Connections per pool. Serval opens two pools |
| `CACHE_BYTE_BUDGET` | `33554432` | Memory for snippets, in bytes. Those served a moment ago can keep up to an eighth more in use |
| `RUST_LOG` | `info` | How much Serval logs |
| `AUTH_MODE` | `none` | `none`, `oauth` or `cloudflare` |
| `OAUTH_ISSUER` | required for `oauth` | The issuer, exactly as in the tokens |
| `OAUTH_AUDIENCE` | required for `oauth` | The audience that a token must have |
| `OAUTH_JWKS_URL` | required for `oauth` | Where the provider publishes its keys |
| `OAUTH_CLIENT_ID` | required for `oauth` | Client id of the dashboard |
| `OAUTH_REDIRECT_URI` | required for `oauth` | `https://<dashboard host>/auth/callback` |
| `OAUTH_SCOPES` | `openid profile email` | What the dashboard asks for |
| `OAUTH_JWKS_CACHE_TTL_SECS` | `300` | How long Serval keeps the keys. At least 60 |
| `CLOUDFLARE_TEAM_DOMAIN` | required for `cloudflare` | `https://<team>.cloudflareaccess.com` |
| `CLOUDFLARE_AUDIENCE` | required for `cloudflare` | AUD tag of the Access application |
| `CLOUDFLARE_CERTS_CACHE_TTL_SECS` | `86400` | How long Serval keeps Cloudflare's keys. At least 3600 |
