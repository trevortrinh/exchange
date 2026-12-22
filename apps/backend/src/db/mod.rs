use anyhow::Context;
use std::time::Duration;
use tokio::time::{sleep, Instant};

// Database connection modules
pub mod ch;
pub mod pg;

pub mod balances;
pub mod candles;
pub mod markets;
pub mod orders;
pub mod tokens;
pub mod trades;
pub mod users;

// Re-export common types
pub use clickhouse::Client;
pub use sqlx::postgres::{PgPool, Postgres};
pub use sqlx::Transaction;

/// How long to wait for the databases at startup. Docker Compose and Railway start every
/// service at once, so the databases may still be booting when the backend runs.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Main database handle with connections to both databases
#[derive(Clone)]
pub struct Db {
    pub postgres: PgPool,
    pub clickhouse: Client,
}

impl Db {
    /// Create a new Db instance with connections to both databases, waiting for them to boot
    /// Uses environment variables PG_URL and CH_URL
    pub async fn connect() -> anyhow::Result<Self> {
        let pg_url = std::env::var("PG_URL").context("PG_URL must be set in environment")?;
        let ch_url = std::env::var("CH_URL").context("CH_URL must be set in environment")?;
        let deadline = Instant::now() + STARTUP_TIMEOUT;

        loop {
            match Self::connect_with_urls(&pg_url, &ch_url).await {
                Err(e) if Instant::now() < deadline => {
                    log::warn!("Databases not ready, retrying: {:#}", e);
                    sleep(RETRY_INTERVAL).await;
                }
                result => return result,
            }
        }
    }

    /// Create a new Db instance with explicit URLs
    /// Useful for testing to avoid environment variable conflicts
    pub async fn connect_with_urls(pg_url: &str, ch_url: &str) -> anyhow::Result<Self> {
        let postgres = pg::create_pool(pg_url)
            .await
            .context("Failed to create PostgreSQL pool")?;

        let clickhouse = ch::create_client(ch_url)
            .await
            .context("Failed to create ClickHouse client")?;

        Ok(Self {
            postgres,
            clickhouse,
        })
    }

    /// Begin a new database transaction
    pub async fn begin_transaction(&self) -> crate::errors::Result<Transaction<'_, Postgres>> {
        Ok(self.postgres.begin().await?)
    }
}
