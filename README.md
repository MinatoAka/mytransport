# mytransport

**A lightweight Rust HTTP client** with retries, rate limiting, timeouts, and custom User-Agent support.

[![test](https://github.com/MinatoAka/mytransport/actions/workflows/rust.yml/badge.svg)](https://github.com/MinatoAka/mytransport/actions/workflows/rust.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

## Features

- Automatic retries for `429` and `5xx` responses
- Exponential backoff with jitter
- Support for `Retry-After` seconds and HTTP dates
- Configurable requests per second
- Total request timeout
- Custom or default `User-Agent`
- `GET`, `POST`, `PUT`, `PATCH`, and `DELETE` support
- Optional retries for request bodies
- Structured error types

## Installation

Add the crate to `Cargo.toml`:

```toml
[dependencies]
mytransport = { git = "https://github.com/MinatoAka/mytransport" }
```

## Quick Start

```rust
use mytransport::Client;
use std::time::Duration;

fn main() -> Result<(), mytransport::Error> {
    let client = Client::builder()
        .retry(3, Duration::from_millis(500))
        .rate_limit(10)
        .timeout(Duration::from_secs(15))
        .user_agent("my-app/1.0")
        .build();

    let response = client.get("https://example.com")?;
    println!("Status: {}", response.status());

    Ok(())
}
```

## POST Request

```rust
use mytransport::{Client, Request};

let client = Client::builder()
    .retry_post(true)
    .build();

let request = Request::post(
    "https://example.com/api",
    br#"{"name":"Rust"}"#.to_vec(),
    "application/json",
);

let response = client.execute(request)?;
println!("Status: {}", response.status());
```

## Configuration

| Option | Default | Description |
|---|---:|---|
| `retry(max, base_wait)` | `3`, `1s` | Maximum retries and initial delay |
| `retry_post(bool)` | `false` | Retry `POST`, `PUT`, and `PATCH` requests |
| `rate_limit(rps)` | `0` | Maximum requests per second |
| `timeout(duration)` | `15s` | Total timeout across attempts |
| `user_agent(value)` | `mytransport/1.0` | Sent in the `User-Agent` header |

> `POST`, `PUT`, and `PATCH` requests are not retried by default to prevent duplicate side effects.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Project Structure

```text
src/
├── lib.rs        # Public API exports
├── client.rs     # Builder, requests, retries, and timeouts
├── retry.rs      # Backoff, Retry-After, and jitter
├── ratelimit.rs  # Request rate limiting
└── error.rs      # Library error types

tests/
├── client_test.rs
└── extended_test.rs
```

## License

MIT — see [LICENSE](LICENSE).
