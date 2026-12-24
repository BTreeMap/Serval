<img src="frontend/public/favicon.svg" width="72" alt="">

# Serval

A self-hosted server for config and text files at stable URLs, with `{{placeholders}}` filled from the query string.

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screens-dark.webp">
  <img src="docs/screens-light.webp" width="820" alt="Two screens of the dashboard: a list of snippets with a field to write a new one, and one snippet with its text and its versions">
</picture>
</p>

Many tools can read their setup from a URL: an install script, cloud-init, a proxy client. Serval gives each file such a URL, one that nobody can guess. Edit the file, and the next request gets the new text from the same address. Serval calls these files snippets.

One snippet can serve many machines, because each request fills in its own values:

```console
$ curl 'https://text.example.com/<id>?name=attic&zone=Europe/Helsinki'
#cloud-config
hostname: attic
timezone: Europe/Helsinki
package_update: true
packages:
  - git
  - htop
  - tmux
```

## Features

- Edit a snippet as often as you like. Its URL stays, and a CDN in front of Serval gets the new text too.
- Write `{{name}}` where a value belongs, and let every request bring its own.
- Go back to any earlier version. Serval keeps them all.
- Link to one exact version when a client must always get the same bytes.
- Sign in with your own OpenID Connect provider or with Cloudflare Access. People see their own snippets, and admins see all of them.
- Use the [JSON API](docs/api.md) for everything the dashboard does.
- Run one 5 MB image and PostgreSQL. A fresh server uses about 15 MB of memory and answers from there.

## Getting started

You need Docker.

```bash
curl -O https://raw.githubusercontent.com/BTreeMap/Serval/main/docker-compose.yml
echo "SERVAL_SERVER_SECRET=$(openssl rand -hex 32)" > .env
docker compose up -d
```

Open `http://localhost:8080`, paste some text and press Create. Copy its link and fetch it with `curl`. Snippets are served from port 3000.

Keep the `.env` file. Serval signs every URL with this secret, so with another one all your URLs stop working.

There is no sign-in yet, so Serval answers only on your own machine.

## On your own domain

Put a reverse proxy or a tunnel with HTTPS in front of both ports, and let it reach port 3000 over HTTP/1.1. Then complete `.env` and run `docker compose up -d` again.

```bash
# From the first start. Never change it: every URL depends on it.
SERVAL_SERVER_SECRET=<64 hex digits>

# Public address of port 3000. Your links begin with it.
DATA_PLANE_PUBLIC_URL=https://text.example.com

# Sign-in to the dashboard on port 8080.
AUTH_MODE=cloudflare
CLOUDFLARE_TEAM_DOMAIN=https://your-team.cloudflareaccess.com
CLOUDFLARE_AUDIENCE=<Application Audience (AUD) tag>
```

The [operations guide](docs/operations.md) covers OpenID Connect, admins, caches and every setting.

## What to expect

- Whoever has a snippet's URL can read it. Port 3000 has no sign-in, so share a URL as you would share the text.
- Nothing can be deleted. Snippets and their versions stay in the database, and their URLs keep working.
- Values from the query string go into the text as they are. Serval does not escape them.
- A snippet is UTF-8 text of up to 2 million characters.
- Run one Serval per database. A second one would not notice an edit made through the first.

## Backups and upgrades

Back up the PostgreSQL database and the `.env` file together. One is no use without the other. The [operations guide](docs/operations.md#backup-and-recovery) has the commands.

To upgrade, run `docker compose pull` and `docker compose up -d`. Serval updates its tables when it starts. The compose file runs `latest`, the newest version on the main branch and the one this page describes. To stay on a [release](https://github.com/BTreeMap/Serval/releases), set `SERVAL_IMAGE_TAG` in `.env` and follow the README of that release, because its settings may differ.

## Contributing

[AGENTS.md](AGENTS.md) has the build commands and the rules every change follows.

MIT licensed. Serval has three siblings: [Lynx](https://github.com/BTreeMap/Lynx) shortens links, [Eider](https://github.com/BTreeMap/Eider) keeps a list of your DuckDuckGo aliases, and [Nuthatch](https://github.com/BTreeMap/Nuthatch) is a server for the Bitwarden apps.
