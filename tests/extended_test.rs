use mytransport::{Client, Request};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug)]
struct Captured {
    method: String,
    user_agent: Option<String>,
    body: Vec<u8>,
}

fn start_mock_capture(
    responses: Vec<(u16, Option<String>)>,
    delay: Duration,
) -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<Captured>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");
    let counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = counter.clone();
    let responses = Arc::new(responses);
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured.clone();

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

            let mut reader = BufReader::new(stream);
            let mut request_line = String::new();
            let _ = reader.read_line(&mut request_line);
            let method = request_line
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string();

            let mut user_agent = None;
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
                if let Some(v) = lower.strip_prefix("user-agent:") {
                    user_agent = Some(v.trim().to_string());
                }
                if let Some(v) = lower.strip_prefix("content-length:") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_len];
            if content_len > 0 {
                let _ = reader.read_exact(&mut body);
            }
            captured_clone.lock().unwrap().push(Captured {
                method,
                user_agent,
                body,
            });

            if !delay.is_zero() {
                thread::sleep(delay);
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

    (url, counter, captured)
}

#[test]
fn test_user_agent_default_is_mytransport() {
    let (url, _, captured) = start_mock_capture(vec![(200, None)], Duration::ZERO);
    let client = Client::builder().timeout(Duration::from_secs(5)).build();
    let resp = client.get(&url).expect("GET harus sukses");
    assert_eq!(resp.status().as_u16(), 200);
    let list = captured.lock().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].user_agent.as_deref(), Some("mytransport/1.0"));
}

#[test]
fn test_user_agent_custom() {
    let (url, _, captured) = start_mock_capture(vec![(200, None)], Duration::ZERO);
    let client = Client::builder()
        .user_agent("myapp/2.0")
        .timeout(Duration::from_secs(5))
        .build();
    let _ = client.get(&url).expect("GET harus sukses");
    let list = captured.lock().unwrap();
    assert_eq!(list[0].user_agent.as_deref(), Some("myapp/2.0"));
}

#[test]
fn test_post_body_replayed_on_retry() {
    let (url, counter, captured) =
        start_mock_capture(vec![(500, None), (500, None), (200, None)], Duration::ZERO);
    let client = Client::builder()
        .retry(3, Duration::from_millis(10))
        .retry_post(true)
        .timeout(Duration::from_secs(5))
        .build();
    let req = Request::post(&url, b"order-123".to_vec(), "application/json");
    let resp = client.execute(req).expect("harus sukses di attempt ke-3");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 3);
    let list = captured.lock().unwrap();
    assert_eq!(list.len(), 3);
    for c in list.iter() {
        assert_eq!(c.body, b"order-123");
        assert_eq!(c.method, "POST");
    }
}

#[test]
fn test_retry_after_http_date_respected() {
    let future = SystemTime::now() + Duration::from_secs(2);
    let date_str = httpdate::fmt_http_date(future);
    let (url, counter, _) =
        start_mock_capture(vec![(500, Some(date_str)), (200, None)], Duration::ZERO);
    let client = Client::builder()
        .retry(3, Duration::from_millis(10))
        .timeout(Duration::from_secs(5))
        .build();
    let start = Instant::now();
    let resp = client
        .get(&url)
        .expect("harus sukses setelah Retry-After date");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 2);
    assert!(start.elapsed() >= Duration::from_millis(900));
}

#[test]
fn test_delete_is_retried() {
    let (url, counter, _) = start_mock_capture(vec![(500, None), (200, None)], Duration::ZERO);
    let client = Client::builder()
        .retry(3, Duration::from_millis(10))
        .timeout(Duration::from_secs(5))
        .build();
    let req = Request::delete(&url);
    let resp = client.execute(req).expect("DELETE harus di-retry");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(counter.load(Ordering::SeqCst), 2);
}

#[test]
fn test_error_message_contains_attempt_count() {
    let (url, counter, _) = start_mock_capture(vec![(500, None)], Duration::ZERO);
    let client = Client::builder()
        .retry(2, Duration::from_millis(10))
        .timeout(Duration::from_secs(5))
        .build();
    let err = client
        .get(&url)
        .expect_err("harus error setelah retry habis");
    let msg = err.to_string();
    assert!(msg.contains("3 attempt"), "pesan error: {msg}");
    assert_eq!(counter.load(Ordering::SeqCst), 3);
}

#[test]
fn test_timeout_returns_error() {
    let (url, _, _) = start_mock_capture(vec![(200, None)], Duration::from_secs(2));
    let client = Client::builder()
        .retry(0, Duration::from_millis(10))
        .timeout(Duration::from_millis(500))
        .build();
    let start = Instant::now();
    let res = client.get(&url);
    assert!(res.is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn test_rate_limit_first_request_fast() {
    let (url, _, _) = start_mock_capture(vec![(200, None); 5], Duration::ZERO);
    let client = Client::builder()
        .rate_limit(5)
        .timeout(Duration::from_secs(5))
        .build();
    let start = Instant::now();
    let resp = client.get(&url).expect("request pertama harus cepat");
    assert_eq!(resp.status().as_u16(), 200);
    assert!(start.elapsed() < Duration::from_millis(150));
}
