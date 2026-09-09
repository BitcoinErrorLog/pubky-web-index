# pubky-web-index

Crawls URLs and publishes them as Pubky link posts. Also keeps a local SQLite index with Open Graph metadata and serves a small search API.

Sources:

- Seed URLs from config
- URLs posted on Nostr relays
- URLs posted on Bluesky (Jetstream)
- Common Crawl CDX (optional)

## Status (2026-09-09)

The tag-writing path here publishes under `/pub/pubky.app/tags/`. On current upstream pubky-nexus (universal tags, PR #777 merged), tags in that folder are ordinary pubky.app tags and do **not** create `Resource` nodes. Only tags under another app folder (e.g. `/pub/jeb.pubky.app/tags/`) become universal tags on external resources. Do not use this repo to seed Nexus external resources.

Resource seeding now lives in the Jeb bot (`pubky-ai-bot-jeb`, resources CLI). The ~133k crawled rows in the local SQLite index are kept only as a candidate pool for Jeb's "links shared on Pubky" adapter, re-ranked by current engagement; they are never bulk-published.

## Build

```sh
cargo build --release
```

## Config

Copy the example and fill in a bot secret and homeserver:

```sh
cp config.example.toml config.toml
cargo run --release -- keygen
```

`config.toml` is gitignored. Do not commit secrets.

Alternatively, configure with environment variables (`BOT_SECRET_KEY`, `HOMESERVER_PUBKEY`, `HOMESERVER_DIRECT_URL`, `PKARR_RELAY_URL`, `ENABLE_NOSTR`, `ENABLE_BLUESKY`, `DB_PATH`, `PORT`).

## Commands

```sh
# Generate a bot keypair
cargo run --release -- keygen

# Crawl seed URLs and publish to the homeserver
cargo run --release -- run

# Index URLs from Nostr (local SQLite only)
cargo run --release -- nostr --max 200

# Index URLs from Bluesky (local SQLite only)
cargo run --release -- bluesky --max 200

# Serve the search API (default port 3334)
cargo run --release -- serve --port 8082

# Periodic crawl + search API
cargo run --release -- daemon

# Local index stats
cargo run --release -- stats
```

## Search API

- `GET /api/search?q=bitcoin&limit=30`
- `GET /api/recent?limit=30`
- `GET /api/stats`

Each record stores URL, title, description, image, site name, domain, language, source (`direct` / `nostr` / `bluesky`), and the Pubky post id.

## Docker

The image runs `daemon` and reads config from environment variables. Mount `/data` if you want the SQLite index to persist:

```sh
docker build -t pubky-web-index .
docker run --rm -p 8082:8080 \
  -e BOT_SECRET_KEY= \
  -e HOMESERVER_PUBKEY= \
  -e HOMESERVER_DIRECT_URL=http://host.docker.internal:6286 \
  -e PORT=8080 \
  -e ENABLE_NOSTR=true \
  -e ENABLE_BLUESKY=true \
  -v "$(pwd)/data:/data" \
  pubky-web-index
```
