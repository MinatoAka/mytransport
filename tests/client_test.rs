use mytransport::retry::{parse_retry_after, should_retry};
use mytransport::{Client, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

// Mock server sederhana pakai TcpListener.
// responses: list status yang dikembalikan sesuai urutan request.
// Kalau request lebih banyak dari list, status terakhir dipakai terus.
fn start_mock(responses: Vec<(u16, Option<String>)>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");
    let counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = counter.clone();
    let responses = Arc::new(responses);

    thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = match stream {
                Ok(s) => s,
                Err(_) => continue,
            };
            let idx = counter_clone.fetch_add(1, Ordering::SeqCst);
            let (status, retry_after) = {
                let r = responses
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| responses.last().cloned().unwrap());
                r
            };

            // Baca request sampai baris kosong, lalu baca body kalau ada
            let mut reader = BufReader::new(stream);
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            if content_len > 0 {
                let mut buf = vec![0u8; content_len];
                let _ = reader.read_exact(&mut buf);
            }

            let reason = match status {
                200 => "OK",
                400 => "Bad Request",
                429 => "Too Many Requests",
                500 => "Internal Server Error",
                _ => "OK",
            };
            let mut resp =
                format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 2\r\nConnection: close\r\n");
            if let Some(ra) = retry_after {
                resp.push_str(&format!("Retry-After: {ra}\r\n"));
            }
            resp.push_str("\r\nOK");

            let mut stream = reader.into_inner();
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });

    (url, counter)
}

#[test]
fn test_post_not_retried_by_default() {
    let (url, counter) = start_mock(vec![(500, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();

    let req = Request::post(&url, b"{}".to_vec(), "application/json");
    let res = client.execute(req);
    assert!(res.is_err());
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[test]
fn test_put_patch_not_retried_by_default() {
    // PUT
    let (url, counter) = start_mock(vec![(500, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();
    let req = Request::put(&url, b"{}".to_vec(), "application/json");
    assert!(client.execute(req).is_err());
    assert_eq!(counter.load(Ordering::SeqCst), 1);

    // PATCH
    let (url, counter) = start_mock(vec![(500, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();
    let req = Request::patch(&url, b"{}".to_vec(), "application/json");
    assert!(client.execute(req).is_err());
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[test]
fn test_post_retried_when_retry_post_true() {
    let (url, counter) = start_mock(vec![(500, None), (500, None), (200, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .retry_post(true)
        .timeout(Duration::from_secs(5))
        .build();

    let req = Request::post(&url, b"{}".to_vec(), "application/json");
    let resp = client
        .execute(req)
        .expect("POST harus sukses di attempt ke-3");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 3);
}

#[test]
fn test_get_retried_on_500_then_success() {
    let (url, counter) = start_mock(vec![(500, None), (500, None), (200, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();

    let resp = client.get(&url).expect("GET harus sukses");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 3);
}

#[test]
fn test_get_not_retried_on_400() {
    let (url, counter) = start_mock(vec![(400, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();

    let resp = client
        .get(&url)
        .expect("400 harus return resp, bukan error");
    assert_eq!(resp.status().as_u16(), 400);
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

#[test]
fn test_get_retried_on_429() {
    let (url, counter) = start_mock(vec![(429, None), (200, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();

    let resp = client.get(&url).expect("429 harus di-retry");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 2);
}

#[test]
fn test_retry_after_respected() {
    let (url, counter) = start_mock(vec![(500, Some("1".to_string())), (200, None)]);
    let client = Client::builder()
        .retry(3, Duration::from_millis(50))
        .timeout(Duration::from_secs(5))
        .build();

    let start = Instant::now();
    let resp = client.get(&url).expect("harus sukses setelah Retry-After");
    let elapsed = start.elapsed();

    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 2);
    // Harus nunggu minimal 1 detik karena Retry-After: 1
    assert!(elapsed >= Duration::from_millis(900));
    assert!(elapsed < Duration::from_secs(3));
}

#[test]
fn test_rate_limit_enforced() {
    let (url, _counter) = start_mock(vec![(200, None); 10]);
    let client = Client::builder()
        .rate_limit(5) // interval 200ms
        .timeout(Duration::from_secs(5))
        .build();

    let start = Instant::now();
    for _ in 0..3 {
        let resp = client.get(&url).expect("GET harus sukses");
        assert_eq!(resp.status().as_u16(), 200);
    }
    let elapsed = start.elapsed();
    // Request 1 langsung, request 2 nunggu 200ms, request 3 nunggu 200ms = total >= 400ms
    assert!(elapsed >= Duration::from_millis(380));
    assert!(elapsed < Duration::from_secs(2));
}

#[test]
fn test_parse_retry_after() {
    assert_eq!(parse_retry_after("2"), Duration::from_secs(2));
    assert_eq!(parse_retry_after("0"), Duration::ZERO);
    assert_eq!(parse_retry_after(""), Duration::ZERO);
    assert_eq!(parse_retry_after("invalid"), Duration::ZERO);

    // Format HTTP-date
    let future = SystemTime::now() + Duration::from_secs(5);
    let date_str = httpdate::fmt_http_date(future);
    let parsed = parse_retry_after(&date_str);
    assert!(parsed >= Duration::from_secs(4));
    assert!(parsed <= Duration::from_secs(6));
}

#[test]
fn test_should_retry() {
    assert!(should_retry(500));
    assert!(should_retry(502));
    assert!(should_retry(429));
    assert!(!should_retry(200));
    assert!(!should_retry(400));
    assert!(!should_retry(404));
}
