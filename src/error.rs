use std::fmt;

#[derive(Debug)]
pub enum Error {
    Reqwest(reqwest::Error),
    InvalidUrl(String),
    Timeout,
    RetryExhausted(String),
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Reqwest(e) => write!(f, "http error: {e}"),
            Error::InvalidUrl(msg) => write!(f, "invalid url: {msg}"),
            Error::Timeout => write!(f, "timeout: total call timeout exceeded"),
            Error::RetryExhausted(msg) => write!(f, "retry exhausted: {msg}"),
            Error::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Reqwest(e)
    }
}
