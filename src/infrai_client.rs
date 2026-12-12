use std::{collections::BTreeMap, path::Path, time::Duration};

use reqwest::{header::RETRY_AFTER, Method, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;

const BASE_URL: &str = "https://api.infrai.cc";
const MAX_ATTEMPTS: usize = 4;

#[derive(Debug, Error)]
pub enum InfraiError {
    #[error("INFRAI_API_KEY is not set")]
    MissingKey,
    #[error("invalid input: {0}")]
    Input(String),
    #[error("Infrai rejected the request ({status}, {code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("transport error: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("invalid response JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("local file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("response did not contain {0}")]
    MissingData(&'static str),
}

#[derive(Clone)]
pub struct InfraiClient {
    http: reqwest::Client,
    api_key: String,
    base_url: &'static str,
}

impl InfraiClient {
    pub fn from_env() -> Result<Self, InfraiError> {
        Ok(Self {
            http: reqwest::Client::new(),
            api_key: std::env::var("INFRAI_API_KEY").map_err(|_| InfraiError::MissingKey)?,
            base_url: BASE_URL,
        })
    }

    pub async fn create_bucket(&self, name: &str) -> Result<(), InfraiError> {
        match self
            .request(Method::POST, "/v1/storage/bucket/create", &BucketRequest { name })
            .await
        {
            Ok::<serde_json::Value, _>(_) => Ok(()),
            Err(InfraiError::Api { code, .. })
                if matches!(
                    code.as_str(),
                    "STORAGE_BUCKET_EXISTS" | "BUCKET_ALREADY_EXISTS" | "ALREADY_EXISTS"
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    pub async fn create_room(&self, name: &str) -> Result<(), InfraiError> {
        let _: serde_json::Value = self
            .request(
                Method::POST,
                "/v1/rtc/room/create",
                &RoomRequest {
                    name,
                    max_participants: 24,
                    empty_timeout_s: 300,
                    region: "auto",
                },
            )
            .await?;
        Ok(())
    }

    pub async fn issue_room_token(&self, room: &str, identity: &str) -> Result<String, InfraiError> {
        let data: TokenData = self
            .request(
                Method::POST,
                "/v1/rtc/token/issue",
                &TokenRequest {
                    room,
                    identity,
                    display_name: identity,
                    ttl_s: 3600,
                    can_publish: true,
                    can_subscribe: true,
                },
            )
            .await?;
        Ok(data.token)
    }

    pub async fn presign_put(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        max_bytes: u64,
    ) -> Result<PresignData, InfraiError> {
        let path = format!(
            "/v1/storage/object/presign/{}/{}",
            encode_path(bucket),
            key.split('/').map(encode_path).collect::<Vec<_>>().join("/")
        );
        let data: PresignData = self
            .request(
                Method::POST,
                &path,
                &PresignRequest {
                    op: "put",
                    expires_seconds: 900,
                    content_type,
                    max_bytes,
                    idempotency_key: format!("archive:{bucket}:{key}:{max_bytes}"),
                },
            )
            .await?;
        Ok(data)
    }

    pub async fn upload_signed(
        &self,
        signed: &PresignData,
        content_type: &str,
        path: &Path,
    ) -> Result<(), InfraiError> {
        let bytes = tokio::fs::read(path).await?;
        let method = signed.method.to_ascii_uppercase();
        let mut request = match method.as_str() {
            "POST" => {
                let mut form = reqwest::multipart::Form::new();
                for (name, value) in signed.fields.iter().flatten() {
                    form = form.text(name.clone(), value.clone());
                }
                let filename = path.file_name().and_then(|name| name.to_str())
                    .ok_or_else(|| InfraiError::Input("upload needs a UTF-8 filename".into()))?;
                let file = reqwest::multipart::Part::bytes(bytes)
                    .file_name(filename.to_owned())
                    .mime_str(content_type)?;
                self.http.post(&signed.url).multipart(form.part("file", file))
            }
            "PUT" => self.http.put(&signed.url).header("Content-Type", content_type).body(bytes),
            _ => return Err(InfraiError::Input(format!("unsupported presign method {}", signed.method))),
        };
        for (name, value) in signed.headers.iter().flatten() {
            request = request.header(name.as_str(), value);
        }
        request.send().await?.error_for_status()?;
        Ok(())
    }

    async fn request<B, T>(&self, method: Method, path: &str, body: &B) -> Result<T, InfraiError>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        for attempt in 0..MAX_ATTEMPTS {
            let response = self
                .http
                .request(method.clone(), format!("{}{path}", self.base_url))
                .bearer_auth(&self.api_key)
                .json(body)
                .send()
                .await?;
            let status = response.status();
            let retry_after = response.headers().get(RETRY_AFTER).and_then(parse_retry_after);
            let bytes = response.bytes().await?;
            let envelope: Envelope<T> = serde_json::from_slice(&bytes)?;

            if status == StatusCode::TOO_MANY_REQUESTS && attempt + 1 < MAX_ATTEMPTS {
                tokio::time::sleep(retry_after.unwrap_or_else(|| Duration::from_millis(250 * 2u64.pow(attempt as u32)))).await;
                continue;
            }
            if !envelope.ok {
                let error = envelope.error.unwrap_or(ApiError {
                    code: "REQUEST_REJECTED".into(),
                    message: "request was rejected".into(),
                });
                return Err(InfraiError::Api {
                    status: status.as_u16(),
                    code: error.code,
                    message: error.message,
                });
            }
            return envelope.data.ok_or(InfraiError::MissingData("data"));
        }
        unreachable!("retry loop always returns on its final attempt")
    }
}

fn parse_retry_after(value: &reqwest::header::HeaderValue) -> Option<Duration> {
    value.to_str().ok()?.parse::<u64>().ok().map(Duration::from_secs)
}

fn encode_path(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[derive(Deserialize)]
struct Envelope<T> {
    ok: bool,
    data: Option<T>,
    error: Option<ApiError>,
    #[allow(dead_code)]
    metadata: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ApiError {
    code: String,
    message: String,
}

#[derive(Serialize)]
struct BucketRequest<'a> {
    name: &'a str,
}

#[derive(Serialize)]
struct RoomRequest<'a> {
    name: &'a str,
    max_participants: u16,
    empty_timeout_s: u32,
    region: &'a str,
}

#[derive(Serialize)]
struct TokenRequest<'a> {
    room: &'a str,
    identity: &'a str,
    display_name: &'a str,
    ttl_s: u32,
    can_publish: bool,
    can_subscribe: bool,
}

#[derive(Serialize)]
struct PresignRequest<'a> {
    op: &'a str,
    expires_seconds: u32,
    content_type: &'a str,
    max_bytes: u64,
    idempotency_key: String,
}

#[derive(Deserialize)]
struct TokenData {
    token: String,
}

#[derive(Deserialize)]
pub struct PresignData {
    pub url: String,
    #[serde(default = "default_upload_method")]
    pub method: String,
    #[serde(default)]
    pub fields: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
}

fn default_upload_method() -> String {
    "PUT".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[tokio::test]
    async fn signed_upload_honors_post_fields_and_put_body() {
        for method in ["POST", "PUT"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    assert_ne!(n, 0);
                    request.extend_from_slice(&buf[..n]);
                    if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
                        let len: usize = headers.lines().find_map(|line| line.strip_prefix("content-length: "))
                            .unwrap().parse().unwrap();
                        if request.len() >= end + 4 + len { break; }
                    }
                }
                stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
                String::from_utf8(request).unwrap()
            });
            let signed: PresignData = serde_json::from_value(serde_json::json!({
                "url": url, "method": method,
                "fields": {"key": "archive/receipt.pdf", "policy": "signed-policy"},
                "headers": {"x-upload-test": "preserved"}
            })).unwrap();
            let path = std::env::current_dir().unwrap().join(format!(".upload-test-{method}.pdf"));
            std::fs::write(&path, b"receipt bytes").unwrap();
            let client = InfraiClient {
                http: reqwest::Client::builder().no_proxy().build().unwrap(),
                api_key: "must-not-be-forwarded".into(), base_url: BASE_URL,
            };
            let result = client.upload_signed(&signed, "application/pdf", &path).await;
            std::fs::remove_file(path).unwrap();
            result.unwrap();
            let request = server.join().unwrap();
            assert!(request.starts_with(&format!("{method} / HTTP/1.1")));
            assert!(request.contains("x-upload-test: preserved"));
            assert!(!request.contains("must-not-be-forwarded"));
            if method == "POST" {
                assert!(request.contains("multipart/form-data; boundary="));
                assert!(request.contains("name=\"key\"\r\n\r\narchive/receipt.pdf"));
                assert!(request.contains("name=\"policy\"\r\n\r\nsigned-policy"));
                assert!(request.contains("name=\"file\"; filename="));
                assert!(request.contains("receipt bytes"));
            } else {
                assert!(request.ends_with("\r\n\r\nreceipt bytes"));
            }
        }
    }
}
