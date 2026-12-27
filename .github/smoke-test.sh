#!/usr/bin/env bash
# smoke-test.sh <image>: starts it as README does, opens page, creates snippet, fetches it.
set -euo pipefail
cd "$(dirname "$0")/.."
docker tag "$1" ghcr.io/btreemap/serval:latest
work=$(mktemp -d)
cp docker-compose.yml "$work"
cd "$work"
echo "SERVAL_SERVER_SECRET=$(openssl rand -hex 32)" >.env
trap 'docker compose logs serval; docker compose down --volumes; rm -r "$work"' EXIT
# Docker Hub fails now and then.
for _ in 1 2 3; do docker compose pull --quiet postgres && break; sleep 5; done
docker compose up --detach
curl -fsS --retry 30 --retry-all-errors --retry-delay 1 http://127.0.0.1:8080/ | grep '<script'
id=$(curl -fsS http://127.0.0.1:8080/api/snippets -H 'content-type: application/json' \
  -d '{"content":"hello {{name}}"}' | jq -r .id)
[ "$(curl -fsS "http://127.0.0.1:3000/$id?name=world")" = "hello world" ]
