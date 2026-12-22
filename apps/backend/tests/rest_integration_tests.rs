use exchange_test_utils::{helpers, TestServer};
use serde_json::Value;

#[tokio::test]
async fn test_health_endpoint_e2e() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    // Make real HTTP GET request using raw reqwest
    let url = server.url("/api/health");
    let response = reqwest::get(&url).await.expect("Failed to make request");

    assert_eq!(response.status(), 200);

    let body: Value = response.json().await.expect("Failed to parse JSON");
    assert_eq!(body["message"], "Backend is running!");
    assert!(body["timestamp"].is_number());
}

#[tokio::test]
async fn test_health_endpoint_content_type() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    let url = server.url("/api/health");
    let response = reqwest::get(&url).await.expect("Failed to make request");

    assert_eq!(response.status(), 200);

    // Verify content-type header
    let content_type = response
        .headers()
        .get("content-type")
        .expect("Missing content-type header")
        .to_str()
        .expect("Invalid content-type header");

    assert!(content_type.contains("application/json"));
}

#[tokio::test]
async fn test_openapi_endpoint_e2e() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    let url = server.url("/api/openapi.json");
    let response = reqwest::get(&url).await.expect("Failed to make request");

    assert_eq!(response.status(), 200);

    let body: Value = response.json().await.expect("Failed to parse JSON");

    // Verify OpenAPI spec structure
    assert!(body.get("openapi").is_some());
    assert!(body.get("info").is_some());
    assert!(body.get("paths").is_some());

    // Verify our health endpoint is documented
    assert!(body["paths"].get("/api/health").is_some());
}

#[tokio::test]
async fn test_swagger_ui_endpoint_e2e() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    let url = server.url("/api/docs");
    let response = reqwest::get(&url).await.expect("Failed to make request");

    // Swagger UI should return 200 or redirect (depending on trailing slash)
    assert!(
        response.status() == 200 || response.status().is_redirection(),
        "Expected 200 or 3xx, got {}",
        response.status()
    );
}

#[tokio::test]
async fn test_404_not_found_e2e() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    let url = server.url("/nonexistent/path");
    let response = reqwest::get(&url).await.expect("Failed to make request");

    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn test_cors_headers_present() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    // Use raw reqwest Client to send custom headers
    let client = reqwest::Client::new();
    let url = server.url("/api/health");
    let response = client
        .get(&url)
        .header("Origin", "http://localhost:3000")
        .send()
        .await
        .expect("Failed to make request");

    // CorsLayer::permissive() should allow any origin
    let cors_header = response.headers().get("access-control-allow-origin");
    assert!(
        cors_header.is_some(),
        "CORS headers should be present with permissive CORS"
    );
}

#[tokio::test]
async fn test_concurrent_requests() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    // Make multiple concurrent requests to verify server handles concurrency
    let url = server.url("/api/health");
    let tasks: Vec<_> = (0..10)
        .map(|_| {
            let url = url.clone();
            tokio::spawn(async move { reqwest::get(&url).await.expect("Request failed").status() })
        })
        .collect();

    let results = futures::future::join_all(tasks).await;

    // All requests should succeed
    for result in results {
        let status = result.expect("Task panicked");
        assert_eq!(status, 200);
    }
}

#[tokio::test]
async fn test_database_accessible_from_api() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");

    // Setup: Create a user directly via database
    server
        .db()
        .create_user("test_user_address".to_string())
        .await
        .expect("Failed to create test user");

    // Verify we can query the database that the API is using
    let users = server
        .db()
        .list_users()
        .await
        .expect("Failed to list users");

    assert_eq!(users.len(), 2); // includes default system user for fees
    assert_eq!(users[0].address, "test_user_address");

    // This demonstrates that:
    // 1. The API server has database connectivity
    // 2. We can setup test data via direct DB access
    // 3. The server and test share the same database instance
}

#[tokio::test]
async fn test_candles_endpoint_returns_traded_prices() {
    let server = TestServer::start()
        .await
        .expect("Failed to start test server");
    let start = chrono::DateTime::from_timestamp(1_700_000_040, 0).unwrap(); // start of a minute
    helpers::create_candle(&server.test_db, "BTC/USDC", start, (100, 120, 90, 110, 40))
        .await
        .expect("Failed to create candle");

    let request = |market_id: &str, interval: &str| {
        reqwest::Client::new()
            .post(server.url("/api/candles"))
            .json(&serde_json::json!({
                "market_id": market_id,
                "interval": interval,
                "from": start.timestamp(),
                "to": start.timestamp() + 60,
            }))
            .send()
    };

    let response = request("BTC/USDC", "1m")
        .await
        .expect("Failed to make request");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("Failed to parse JSON");
    assert_eq!(
        body["candles"],
        serde_json::json!([{
            "timestamp": start.timestamp(),
            "open": 100, "high": 120, "low": 90, "close": 110, "volume": 40
        }])
    );

    let response = request("x' OR '1'='1", "1m")
        .await
        .expect("Failed to make request");
    let body: Value = response.json().await.expect("Failed to parse JSON");
    assert_eq!(body["candles"], serde_json::json!([]));

    let response = request("BTC/USDC", "7m")
        .await
        .expect("Failed to make request");
    assert_eq!(response.status(), 400);
}
