use crate::db::Db;
use crate::errors::Result;
use crate::models::{
    api::ApiCandle,
    db::{CandleRow, ClickHouseTradeRow},
    domain::{Candle, Trade},
};
use chrono::{DateTime, Utc};

impl Db {
    /// Insert a trade into ClickHouse for tick data
    /// This will automatically trigger the materialized views to aggregate into candles
    /// The AggregatingMergeTree will handle merging and pre-aggregating the data
    pub async fn insert_trade_to_clickhouse(&self, trade: &Trade) -> Result<()> {
        let trade_row = ClickHouseTradeRow {
            id: trade.id.to_string(),
            market_id: trade.market_id.clone(),
            buyer_address: trade.buyer_address.clone(),
            seller_address: trade.seller_address.clone(),
            buyer_order_id: trade.buyer_order_id.to_string(),
            seller_order_id: trade.seller_order_id.to_string(),
            price: trade.price,
            size: trade.size,
            side: match trade.side {
                crate::models::domain::Side::Buy => "buy".to_string(),
                crate::models::domain::Side::Sell => "sell".to_string(),
            },
            timestamp: trade.timestamp.timestamp() as u32,
        };

        let mut insert = self
            .clickhouse
            .insert::<ClickHouseTradeRow>("trades")
            .await?;
        insert.write(&trade_row).await?;
        insert.end().await?;

        Ok(())
    }

    /// Get candles for a market at a specific interval
    /// Uses -Merge combinators to finalize aggregate states from AggregatingMergeTree
    pub async fn get_candles(
        &self,
        market_id: &str,
        interval: &str, // '1m', '5m', '15m', '1h', '1d'
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Candle>> {
        // Query with -Merge combinators to finalize aggregate states
        // GROUP BY ensures proper aggregation of any unmerged parts
        let candles = self
            .clickhouse
            .query(
                "SELECT
                timestamp,
                argMinMerge(open_state) as open,
                maxMerge(high_state) as high,
                minMerge(low_state) as low,
                argMaxMerge(close_state) as close,
                sumMerge(volume_state) as volume
            FROM exchange.candles
            WHERE market_id = ? AND interval = ? AND timestamp >= ? AND timestamp < ?
            GROUP BY timestamp
            ORDER BY timestamp ASC",
            )
            .bind(market_id)
            .bind(interval)
            .bind(start.timestamp() as u32)
            .bind(end.timestamp() as u32)
            .fetch_all::<CandleRow>()
            .await?;

        Ok(candles
            .into_iter()
            .map(|row| Candle {
                market_id: market_id.to_string(),
                timestamp: DateTime::from_timestamp(row.timestamp as i64, 0)
                    .unwrap_or(DateTime::UNIX_EPOCH),
                open: row.open,
                high: row.high,
                low: row.low,
                close: row.close,
                volume: row.volume,
            })
            .collect())
    }

    /// Get candles for API with support for countBack parameter
    /// Returns candles as ApiCandle with timestamp aggregation and optional limit
    /// Uses -Merge combinators to finalize aggregate states
    pub async fn get_candles_for_api(
        &self,
        market_id: &str,
        interval: &str,
        from: i64,
        to: i64,
        count_back: Option<usize>,
    ) -> Result<Vec<ApiCandle>> {
        // GROUP BY includes all three key columns, even though market_id and interval
        // are in the WHERE clause, to aggregate parts that ClickHouse has not merged yet
        let mut query = "SELECT
                toUnixTimestamp(timestamp) as timestamp,
                argMinMerge(open_state) as open,
                maxMerge(high_state) as high,
                minMerge(low_state) as low,
                argMaxMerge(close_state) as close,
                sumMerge(volume_state) as volume
            FROM exchange.candles
            WHERE market_id = ?
              AND interval = ?
              AND timestamp >= toDateTime(?)
              AND timestamp <= toDateTime(?)
            GROUP BY market_id, interval, timestamp
            ORDER BY timestamp"
            .to_string();

        // countBack asks for the last N bars: take them newest first, then restore the order
        let count_back = count_back.filter(|n| *n > 0);
        if let Some(n) = count_back {
            query.push_str(&format!(" DESC LIMIT {}", n));
        }

        let mut candles: Vec<ApiCandle> = self
            .clickhouse
            .query(&query)
            .bind(market_id)
            .bind(interval)
            .bind(from)
            .bind(to)
            .fetch_all()
            .await?;

        if count_back.is_some() {
            candles.reverse();
        }

        Ok(candles)
    }

    /// Get recent trades for a market (tick data)
    pub async fn get_recent_trades(&self, market_id: &str, limit: u32) -> Result<Vec<Trade>> {
        let limit = std::cmp::min(limit, 1000);

        let trades = self
            .clickhouse
            .query("SELECT id, market_id, buyer_address, seller_address, buyer_order_id, seller_order_id, price, size, timestamp FROM trades WHERE market_id = ? ORDER BY timestamp DESC LIMIT ?")
            .bind(market_id)
            .bind(limit)
            .fetch_all::<ClickHouseTradeRow>()
            .await?;

        Ok(trades
            .into_iter()
            .filter_map(|row| {
                Some(Trade {
                    id: uuid::Uuid::parse_str(&row.id).ok()?,
                    market_id: row.market_id,
                    buyer_address: row.buyer_address,
                    seller_address: row.seller_address,
                    buyer_order_id: uuid::Uuid::parse_str(&row.buyer_order_id).ok()?,
                    seller_order_id: uuid::Uuid::parse_str(&row.seller_order_id).ok()?,
                    price: row.price,
                    size: row.size,
                    side: if row.side == "buy" {
                        crate::models::domain::Side::Buy
                    } else {
                        crate::models::domain::Side::Sell
                    },
                    timestamp: DateTime::from_timestamp(row.timestamp as i64, 0)
                        .unwrap_or(DateTime::UNIX_EPOCH),
                })
            })
            .collect())
    }
}
