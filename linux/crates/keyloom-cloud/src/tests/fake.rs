//! Port of FakeHTTP.swift: records requests and answers them with a handler.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use keyloom_sync::SyncError;

use crate::*;

#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl Reply {
    pub fn status(status: u16) -> Self {
        Reply {
            status,
            ..Reply::default()
        }
    }

    pub fn ok() -> Self {
        Self::status(200)
    }

    pub fn body(body: Vec<u8>) -> Self {
        Reply {
            status: 200,
            body,
            headers: Vec::new(),
        }
    }

    pub fn json(value: serde_json::Value) -> Self {
        Self::json_status(value, 200)
    }

    pub fn json_status(value: serde_json::Value, status: u16) -> Self {
        Reply {
            status,
            body: value.to_string().into_bytes(),
            headers: vec![("Content-Type".into(), "application/json".into())],
        }
    }
}

type Handler = Box<dyn Fn(&HttpRequest) -> Reply + Send + Sync>;

pub struct FakeHttp {
    pub requests: Mutex<Vec<HttpRequest>>,
    handler: Handler,
}

impl FakeHttp {
    pub fn new(handler: impl Fn(&HttpRequest) -> Reply + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(FakeHttp {
            requests: Mutex::new(Vec::new()),
            handler: Box::new(handler),
        })
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl HttpClient for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, SyncError> {
        self.requests.lock().unwrap().push(request.clone());
        let r = (self.handler)(request);
        Ok(HttpResponse {
            status: r.status,
            headers: r.headers,
            body: r.body,
        })
    }
}

pub fn far_future() -> DateTime<Utc> {
    DateTime::from_timestamp(32_503_680_000, 0).unwrap() // year 3000
}

/// An AuthorizedClient whose token never expires, for transport tests.
pub fn fake_authorized(http: &Arc<FakeHttp>, provider: CloudProvider) -> AuthorizedClient {
    let name = provider.display_name.clone();
    let tokens = AccessTokenProvider::new(
        provider,
        Arc::new(InMemoryCredentialStore::new()),
        http.clone(),
        Some(("test-token".into(), far_future())),
    );
    AuthorizedClient::new(http.clone(), Arc::new(tokens), name)
}

pub fn google() -> CloudProvider {
    CloudProvider::google("test", None)
}

pub fn microsoft() -> CloudProvider {
    CloudProvider::microsoft("test")
}

/// Query items of a URL (first value wins).
pub fn query(url: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in url::Url::parse(url).unwrap().query_pairs() {
        out.entry(k.into_owned()).or_insert(v.into_owned());
    }
    out
}

pub fn path(url: &str) -> String {
    url::Url::parse(url).unwrap().path().to_string()
}

pub fn host(url: &str) -> String {
    url::Url::parse(url)
        .unwrap()
        .host_str()
        .unwrap_or("")
        .to_string()
}
