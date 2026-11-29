use crate::error::Error;
use crate::ratelimit::RateLimiter;
use crate::retry::{
    jitter_0_2000_ms, parse_retry_after, should_retry, sleep_with_deadline, MAX_RETRY_WAIT,
};
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT};
use reqwest::Method;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Self {
            method: Method::GET,
            url: url.to_string(),
            headers: HeaderMap::new(),
            body: None,
        }
    }

    pub fn post(url: &str, body: Vec<u8>, content_type: &str) -> Self {
        let mut headers = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(content_type) {
            headers.insert("Content-Type", v);
        }
        Self {
            method: Method::POST,
            url: url.to_string(),
            headers,
            body: Some(body),
        }
    }

    pub fn put(url: &str, body: Vec<u8>, content_type: &str) -> Self {
        let mut headers = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(content_type) {
            headers.insert("Content-Type", v);
        }
        Self {
            method: Method::PUT,
            url: url.to_string(),
            headers,
            body: Some(body),
        }
    }

    pub fn patch(url: &str, body: Vec<u8>, content_type: &str) -> Self {
        let mut headers = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(content_type) {
            headers.insert("Content-Type", v);
        }
        Self {
            method: Method::PATCH,
            url: url.to_string(),
            headers,
            body: Some(body),
        }
    }

    pub fn delete(url: &str) -> Self {
        Self {
            method: Method::DELETE,
            url: url.to_string(),
            headers: HeaderMap::new(),
            body: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Config {
    max_retries: usize,
    base_wait: Duration,
    retry_post: bool,
    timeout: Duration,
    user_agent: String,
}

pub struct ClientBuilder {
    max_retries: usize,
    base_wait: Duration,
    retry_post: bool,
    rate_limit: u32,
    timeout: Duration,
    user_agent: String,
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_wait: Duration::from_secs(1),
            retry_post: false,
            rate_limit: 0,
            timeout: Duration::from_secs(15),
            user_agent: "mytransport/1.0".to_string(),
        }
    }
}

impl ClientBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn retry(mut self, max_retries: usize, base_wait: Duration) -> Self {
        self.max_retries = max_retries;
        self.base_wait = base_wait;
        self
    }
    // Kalau true, POST, PUT, PATCH jadi ikut di-retry.
    // Kalau false, 3 method itu cuma jalan 1 kali.
    pub fn retry_post(mut self, enable: bool) -> Self {
        self.retry_post = enable;
        self
    }
    pub fn rate_limit(mut self, req_per_sec: u32) -> Self {
        self.rate_limit = req_per_sec;
        self
    }
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }
    pub fn user_agent(mut self, ua: impl Into<String>) -> Self {
        self.user_agent = ua.into();
        self
    }
    pub fn build(self) -> Client {
        let limiter = if self.rate_limit == 0 {
            None
        } else {
            Some(Arc::new(RateLimiter::new(self.rate_limit)))
        };
        Client {
            config: Config {
                max_retries: self.max_retries,
                base_wait: self.base_wait,
                retry_post: self.retry_post,
                timeout: self.timeout,
                user_agent: self.user_agent,
            },
            limiter,
        }
    }
}

#[derive(Clone)]
pub struct Client {
    config: Config,
    limiter: Option<Arc<RateLimiter>>,
}

fn is_no_retry_method(method: &Method) -> bool {
    *method == Method::POST || *method == Method::PUT || *method == Method::PATCH
}

impl Client {
    pub fn new() -> Self {
        ClientBuilder::new().build()
    }
    pub fn builder() -> ClientBuilder {
        ClientBuilder::new()
    }

    pub fn get(&self, url: &str) -> Result<reqwest::blocking::Response, Error> {
        self.execute(Request::get(url))
    }

    pub fn execute(&self, req: Request) -> Result<reqwest::blocking::Response, Error> {
        let deadline = Instant::now() + self.config.timeout;

        if let Some(l) = &self.limiter {
            if !l.wait_with_deadline(deadline) {
                return Err(Error::Timeout);
            }
        }

        // Ini bagian yang diubah:
        // Kalau method-nya POST / PUT / PATCH dan retry_post masih false,
        // max_attempts jadi 0, artinya cuma 1 kali jalan, tidak retry.
        let max_attempts = if is_no_retry_method(&req.method) && !self.config.retry_post {
            0
        } else {
            self.config.max_retries
        };

        let mut wait = self.config.base_wait;
        let mut last_err = String::new();
        let mut attempts = 0usize;

        for attempt in 0..=max_attempts {
            let now = Instant::now();
            if now >= deadline {
                return Err(Error::Timeout);
            }
            let remaining = deadline - now;
            attempts += 1;

            let http = reqwest::blocking::Client::builder()
                .timeout(remaining)
                .build()?;

            let mut rb = http.request(req.method.clone(), req.url.clone());
            for (k, v) in req.headers.iter() {
                rb = rb.header(k, v);
            }
            if !req.headers.contains_key(USER_AGENT) {
                rb = rb.header(USER_AGENT, self.config.user_agent.clone());
            }
            if let Some(body) = &req.body {
                rb = rb.body(body.clone());
            }

            match rb.send() {
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    if !should_retry(code) {
                        return Ok(resp);
                    }
                    let retry_after = resp
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .map(parse_retry_after)
                        .unwrap_or(Duration::ZERO);
                    let _ = resp.text();
                    last_err = format!("HTTP {code}");

                    if attempt == max_attempts {
                        break;
                    }
                    let delay = if retry_after > Duration::ZERO {
                        retry_after
                    } else {
                        let jitter = Duration::from_millis(jitter_0_2000_ms());
                        let d = wait + jitter;
                        wait *= 2;
                        if wait > MAX_RETRY_WAIT {
                            wait = MAX_RETRY_WAIT;
                        }
                        d.min(MAX_RETRY_WAIT)
                    };
                    if !sleep_with_deadline(delay, deadline) {
                        return Err(Error::Timeout);
                    }
                    continue;
                }
                Err(e) => {
                    last_err = e.to_string();
                    if attempt == max_attempts {
                        break;
                    }
                    let jitter = Duration::from_millis(jitter_0_2000_ms());
                    let delay = (wait + jitter).min(MAX_RETRY_WAIT);
                    wait *= 2;
                    if wait > MAX_RETRY_WAIT {
                        wait = MAX_RETRY_WAIT;
                    }
                    if !sleep_with_deadline(delay, deadline) {
                        return Err(Error::Timeout);
                    }
                    continue;
                }
            }
        }

        Err(Error::RetryExhausted(format!(
            "gagal setelah {attempts} attempt: {last_err}"
        )))
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}
