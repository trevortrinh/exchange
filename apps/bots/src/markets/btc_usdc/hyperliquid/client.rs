use super::types::{HlMessage, L2BookData, Subscription, SubscriptionRequest, TradeData};
use anyhow::{bail, Result};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tracing::{debug, error, info, warn};

const HYPERLIQUID_WS: &str = "wss://api.hyperliquid.xyz/ws";
const RECONNECT_DELAY: Duration = Duration::from_secs(5);
/// The order book feed sends several messages a second, so a minute of silence means a dead connection.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

pub struct HyperliquidClient {
    coin: String,
}

impl HyperliquidClient {
    pub fn new(coin: String) -> Self {
        Self { coin }
    }

    /// Start streaming orderbook and trades, reconnecting until the receiver is dropped
    pub async fn start(&self) -> Result<(mpsc::Receiver<HlMessage>, tokio::task::JoinHandle<()>)> {
        let (tx, rx) = mpsc::channel(1000);

        let coin = self.coin.clone();

        // Spawn WebSocket handler
        let handle = tokio::spawn(async move {
            while !tx.is_closed() {
                if let Err(e) = Self::stream(&coin, &tx).await {
                    error!("Hyperliquid stream error: {}", e);
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        });

        Ok((rx, handle))
    }

    /// Stream orderbook and trades from Hyperliquid
    /// Note: Using just the coin symbol (e.g., "BTC") automatically connects to perpetual futures,
    /// which are much more active than spot markets
    async fn stream(coin: &str, tx: &mpsc::Sender<HlMessage>) -> Result<()> {
        info!("Connecting to Hyperliquid WebSocket for {} PERP", coin);

        let (ws_stream, _) = connect_async(HYPERLIQUID_WS).await?;
        let (mut write, mut read) = ws_stream.split();

        // Subscribe to L2 orderbook (perps by default)
        let l2_sub = SubscriptionRequest {
            method: "subscribe".to_string(),
            subscription: Subscription {
                sub_type: "l2Book".to_string(),
                coin: coin.to_string(),
                n_sig_figs: Some(5), // Aggregate to 5 significant figures for finer granularity
            },
        };

        let l2_msg = serde_json::to_string(&l2_sub)?;
        write.send(Message::Text(l2_msg.into())).await?;
        info!("Subscribed to L2 book for {} PERP", coin);

        // Subscribe to trades (perps by default)
        let trade_sub = SubscriptionRequest {
            method: "subscribe".to_string(),
            subscription: Subscription {
                sub_type: "trades".to_string(),
                coin: coin.to_string(),
                n_sig_figs: None, // Not applicable for trades
            },
        };

        let trade_msg = serde_json::to_string(&trade_sub)?;
        write.send(Message::Text(trade_msg.into())).await?;
        info!("Subscribed to trades for {} PERP", coin);

        // Process messages
        loop {
            let msg = match tokio::time::timeout(READ_TIMEOUT, read.next()).await {
                Ok(Some(msg)) => msg,
                Ok(None) => break,
                Err(_) => bail!("no messages for {:?}", READ_TIMEOUT),
            };
            match msg {
                Ok(Message::Text(text)) => {
                    // Try to parse as generic message wrapper
                    if let Ok(wrapper) = serde_json::from_str::<serde_json::Value>(&text) {
                        let channel = wrapper.get("channel").and_then(|v| v.as_str());

                        match channel {
                            Some("l2Book") => {
                                if let Ok(book) = serde_json::from_value::<L2BookData>(
                                    wrapper.get("data").cloned().unwrap_or_default(),
                                ) {
                                    if tx.send(HlMessage::L2Book(book)).await.is_err() {
                                        warn!("Receiver dropped");
                                        break;
                                    }
                                }
                            }
                            Some("trades") => {
                                if let Ok(trades) = serde_json::from_value::<Vec<TradeData>>(
                                    wrapper.get("data").cloned().unwrap_or_default(),
                                ) {
                                    if tx.send(HlMessage::Trade(trades)).await.is_err() {
                                        warn!("Receiver dropped");
                                        break;
                                    }
                                }
                            }
                            _ => {
                                debug!("Unknown channel or message: {}", text);
                            }
                        }
                    }
                }
                Ok(Message::Ping(data)) => {
                    let _ = write.send(Message::Pong(data)).await;
                }
                Ok(Message::Close(_)) => {
                    info!("WebSocket closed by server");
                    break;
                }
                Err(e) => {
                    error!("WebSocket error: {}", e);
                    break;
                }
                _ => {}
            }
        }

        Ok(())
    }
}
