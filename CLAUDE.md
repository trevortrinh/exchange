# exchange

Crypto exchange: Rust backend with a matching engine, Next.js frontend, market-making bots. Setup and architecture: README.md.

- `just db` starts PostgreSQL and ClickHouse in Docker and sets up the schema. `just backend`, `just frontend` and `just bots` each run one service.
- `just test` runs the Rust tests. It starts its own database containers, so Docker must be running.
- CI runs `just build`, `just types`, `just fmt`, `just lint`, `just typecheck` and `just test`. It fails if `just types` or `just fmt` changes a file.

## Layout

- `apps/backend/src/api/`: REST and WebSocket handlers. Routes and the OpenAPI list are in `api/rest/mod.rs`.
- `apps/backend/src/engine/`: order book, matcher and trade executor.
- `apps/backend/src/db/`: queries. PostgreSQL migrations are in `db/pg/migrations/`, the ClickHouse schema is `db/ch/schema.sql`. The backend applies both at startup.
- `apps/backend/config.toml`: tokens and markets. `init_exchange` creates them.
- `apps/bots/config.toml`: which bots run, and their settings.
- `packages/shared/`: OpenAPI and WebSocket schemas, generated from the Rust types.

## Rules

- After you change an API type in `apps/backend/src/models/`, run `just types`. Do not edit the generated SDK types by hand.
- After you change a `query!` macro, run `just db-prepare` and commit `.sqlx/`. Docker builds and CI have no database.
- Keep `CLICKHOUSE_TAG` in `packages/test-utils/src/db.rs` equal to the tag in `apps/clickhouse/Dockerfile`.
- The Railway template builds from `main`, so a merge there changes what every new deploy gets.
