use crate::{AppState, config::Config};
use axum::{
    Form, Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rand::TryRngCore;
use serde::Deserialize;
use serde_json::json;
use std::{borrow::Cow, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::Semaphore;
use tower_http::cors::{Any, CorsLayer};
use url::Url;

const MAX_REQUEST_BYTES: usize = 256 * 1024;
const SHORT_KEY_ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const RESERVED: &[&str] = &["short", "api", "admin"];

#[derive(Clone)]
struct Admission {
    permits: Arc<Semaphore>,
    timeout: Duration,
}

/// Assemble short-link creation, redirect, and health-check endpoints.
pub fn router(state: AppState) -> Router {
    let cors = state
        .config
        .cors_enabled
        .then(|| cors_layer(&state.config.cors_origins));
    let admission = Admission {
        permits: Arc::new(Semaphore::new(state.config.max_concurrent_requests)),
        timeout: Duration::from_secs(state.config.request_timeout_secs),
    };
    let index_html = Bytes::from(include_str!("../public/index.html").replace(
        "{{MAX_LONG_URL_CHARS}}",
        &state.config.max_long_url_chars.to_string(),
    ));
    let router = Router::new()
        .route("/", get(move || index(index_html)))
        .route("/app.js", get(javascript))
        .route("/styles.css", get(stylesheet))
        .route("/logo.svg", get(logo_svg))
        .route("/logo.png", get(logo))
        .route("/favicon.ico", get(favicon))
        .route("/api/healthz", get(health))
        .route("/api/readyz", get(ready))
        .route("/short", post(create))
        .route("/api/short", post(create))
        .route("/{short_key}", get(resolve).head(resolve))
        .fallback(not_found)
        .with_state(state)
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .layer(middleware::from_fn_with_state(admission, admit))
        // This also strips JSON error bodies for HEAD, including fallback errors.
        .layer(middleware::from_fn(strip_head_body));
    // CORS is outermost so preflights avoid storage/authentication and overload
    // responses still carry the CORS headers a browser needs to read them.
    // Disabled means no CORS middleware, including no preflight interception.
    match cors {
        Some(cors) => router.layer(cors),
        None => router,
    }
}

fn cors_layer(origins: &str) -> CorsLayer {
    let layer = CorsLayer::new()
        .allow_methods([Method::GET, Method::HEAD, Method::POST, Method::OPTIONS])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static("x-api-key"),
        ])
        .expose_headers([
            header::LOCATION,
            HeaderName::from_static("subscription-userinfo"),
            HeaderName::from_static("profile-update-interval"),
        ])
        .max_age(Duration::from_secs(3600));
    if origins == "*" {
        layer.allow_origin(Any)
    } else {
        // Config validates origins before this function is called.
        let origins: Vec<HeaderValue> = origins.split(',').filter_map(|v| v.parse().ok()).collect();
        layer.allow_origin(origins)
    }
}

async fn admit(State(admission): State<Admission>, request: Request, next: Next) -> Response {
    let Ok(_permit) = admission.permits.clone().try_acquire_owned() else {
        let mut response = error(
            StatusCode::SERVICE_UNAVAILABLE,
            1002,
            "server busy; retry shortly",
        );
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return response;
    };
    match tokio::time::timeout(admission.timeout, next.run(request)).await {
        Ok(response) => response,
        Err(_) => error(StatusCode::GATEWAY_TIMEOUT, 1002, "request timed out"),
    }
}

async fn strip_head_body(request: Request, next: Next) -> Response {
    let is_head = request.method() == Method::HEAD;
    let mut response = next.run(request).await;
    if is_head {
        *response.body_mut() = Body::empty();
    }
    response
}

async fn index(html: Bytes) -> impl IntoResponse {
    (
        [
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Html(html),
    )
}

async fn javascript() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("../public/app.js"),
    )
}

async fn stylesheet() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("../public/styles.css"),
    )
}

async fn logo_svg() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("../public/logo.svg"),
    )
}

async fn logo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png")],
        include_bytes!("../public/logo.png").as_slice(),
    )
}

async fn favicon() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/x-icon")],
        include_bytes!("../public/favicon.ico").as_slice(),
    )
}

async fn health() -> impl IntoResponse {
    (StatusCode::OK, "ok\n")
}

async fn ready(State(state): State<AppState>) -> Response {
    match state.store.ping().await {
        Ok(()) => (StatusCode::OK, "ready\n").into_response(),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, 1002, "storage unavailable"),
    }
}

async fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, 1002, "not found")
}

async fn resolve(State(state): State<AppState>, Path(short_key): Path<String>) -> Response {
    if short_key.len() > 1024 {
        return error(
            StatusCode::NOT_FOUND,
            1002,
            "short URL not found or expired",
        );
    }
    match state.store.resolve(&short_key).await {
        Ok(Some(long_url)) => {
            let Ok(location) = HeaderValue::from_str(&long_url) else {
                return error(StatusCode::BAD_GATEWAY, 1002, "stored URL is invalid");
            };
            let status =
                StatusCode::from_u16(state.config.redirect_status).unwrap_or(StatusCode::FOUND);
            let mut response = Response::new(Body::empty());
            *response.status_mut() = status;
            response.headers_mut().insert(header::LOCATION, location);
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Ok(None) => error(
            StatusCode::NOT_FOUND,
            1002,
            "short URL not found or expired",
        ),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, 1002, "storage unavailable"),
    }
}

#[derive(Default, Deserialize)]
struct CreateInput {
    #[serde(rename = "longUrl", default)]
    long_url: String,
    #[serde(rename = "shortKey", default)]
    short_key: String,
}

async fn parse_input(request: Request, state: &AppState) -> Result<CreateInput, StatusCode> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim();
    match content_type {
        "application/json" => Json::<CreateInput>::from_request(request, state)
            .await
            .map(|v| v.0)
            .map_err(|e| e.status()),
        "application/x-www-form-urlencoded" => Form::<CreateInput>::from_request(request, state)
            .await
            .map(|v| v.0)
            .map_err(|e| e.status()),
        "multipart/form-data" => {
            let mut multipart = Multipart::from_request(request, state)
                .await
                .map_err(|e| e.status())?;
            let mut input = CreateInput::default();
            while let Some(field) = multipart.next_field().await.map_err(|e| e.status())? {
                let name = field.name().unwrap_or("").to_owned();
                let text = field.text().await.map_err(|e| e.status())?;
                match name.as_str() {
                    "longUrl" => input.long_url = text,
                    "shortKey" => input.short_key = text,
                    _ => {}
                }
            }
            Ok(input)
        }
        _ => Err(StatusCode::UNSUPPORTED_MEDIA_TYPE),
    }
}

async fn create(State(state): State<AppState>, request: Request) -> Response {
    let legacy = request.uri().path() == "/short";
    if !authorized(request.headers(), state.config.api_token.as_deref()) {
        return error(StatusCode::UNAUTHORIZED, 1002, "API token required");
    }
    let public_base_url = match request_public_base(&state.config, request.headers()) {
        Ok(base) => base,
        Err(message) => return input_error(legacy, StatusCode::BAD_REQUEST, message),
    };
    let input = match parse_input(request, &state).await {
        Ok(input) => input,
        Err(StatusCode::PAYLOAD_TOO_LARGE) => {
            return error(
                StatusCode::PAYLOAD_TOO_LARGE,
                1001,
                "request body exceeds 256 KiB",
            );
        }
        Err(status) => {
            return input_error(
                legacy,
                status,
                "invalid parameters or unsupported content type",
            );
        }
    };
    let aliases = state
        .config
        .public_base_urls
        .iter()
        .map(String::as_str)
        .chain(
            state
                .config
                .public_base_urls
                .is_empty()
                .then_some(public_base_url.as_str()),
        );
    let long_url =
        match normalize_long_url(&input.long_url, aliases, state.config.max_long_url_chars) {
            Ok(url) => url,
            Err(message) => return input_error(legacy, StatusCode::BAD_REQUEST, &message),
        };
    if !input.short_key.is_empty()
        && let Err(message) = validate_short_key(&input.short_key)
    {
        return input_error(legacy, StatusCode::BAD_REQUEST, message);
    }
    let generated = input.short_key.is_empty();
    for _ in 0..4 {
        let key = if generated {
            match random_short_key() {
                Ok(key) => key,
                Err(()) => {
                    return error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        1002,
                        "short key generation unavailable",
                    );
                }
            }
        } else {
            input.short_key.clone()
        };
        if generated && validate_short_key(&key).is_err() {
            continue;
        }
        match state
            .store
            .claim(
                &key,
                &long_url,
                Duration::from_secs(state.config.short_ttl_secs),
            )
            .await
        {
            Ok(true) => {
                let status = if legacy {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                };
                let short_url = format!("{public_base_url}/{key}");
                let mut response =
                    (status, Json(json!({"Code": 1, "ShortUrl": short_url}))).into_response();
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return response;
            }
            Ok(false) if !generated => {
                return input_error(
                    legacy,
                    StatusCode::CONFLICT,
                    "short key already exists; choose another key",
                );
            }
            Ok(false) => continue,
            // Never retry a write after an ambiguous network failure: it may
            // already have succeeded and its result must not become a collision.
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE, 1002, "storage unavailable"),
        }
    }
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        1002,
        "could not allocate a short key; retry shortly",
    )
}

/// Resolve the public origin for this request. Forwarded headers are deliberately
/// ignored: deployments terminating HTTPS should configure the explicit origin.
fn request_public_base(config: &Config, headers: &HeaderMap) -> Result<String, &'static str> {
    let request_base = request_host_base(headers);
    let Some(default) = config.public_base_urls.first() else {
        return request_base;
    };
    if let Ok(request_base) = request_base {
        let authority = request_base
            .strip_prefix("http://")
            .ok_or("invalid Host header")?;
        for origin in &config.public_base_urls {
            let public = Url::parse(origin).map_err(|_| "invalid configured public origin")?;
            let request = Url::parse(&format!("{}://{authority}", public.scheme()))
                .map_err(|_| "invalid Host header")?;
            if same_authority(&request, &public) {
                return Ok(origin.clone());
            }
        }
    }
    // A configured default is safe even when the request omitted/malformed Host.
    Ok(default.clone())
}

fn request_host_base(headers: &HeaderMap) -> Result<String, &'static str> {
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts
        .next()
        .and_then(|value| value.to_str().ok())
        .ok_or("a valid Host header is required when public_base_urls is empty")?;
    if hosts.next().is_some()
        || host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || host.contains('@')
    {
        return Err("invalid Host header");
    }
    let authority: axum::http::uri::Authority = host.parse().map_err(|_| "invalid Host header")?;
    if authority.host().is_empty() || authority.port().is_some_and(|port| port.as_u16() == 0) {
        return Err("invalid Host header");
    }
    let base = format!("http://{host}");
    let parsed = Url::parse(&base).map_err(|_| "invalid Host header")?;
    if parsed.host_str().is_none()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("invalid Host header");
    }
    Ok(base)
}

fn authorized(headers: &HeaderMap, configured: Option<&str>) -> bool {
    let Some(expected) = configured else {
        return true;
    };
    let candidate = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .or_else(|| headers.get("x-api-key").and_then(|v| v.to_str().ok()));
    candidate.is_some_and(|candidate| bool::from(candidate.as_bytes().ct_eq(expected.as_bytes())))
}

fn input_error(legacy: bool, status: StatusCode, message: &str) -> Response {
    error(if legacy { StatusCode::OK } else { status }, 1001, message)
}

fn error(status: StatusCode, code: u16, message: &str) -> Response {
    let mut response = (
        status,
        Json(json!({"Code": code, "Message": message, "Data": null})),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn validate_short_key(key: &str) -> Result<(), &'static str> {
    if key.is_empty() || key.len() > 20 {
        return Err("short key must contain 1 to 20 characters");
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("short key may contain only letters, digits, hyphens, and underscores");
    }
    if RESERVED.contains(&key) {
        return Err("short key is reserved");
    }
    Ok(())
}

fn normalize_long_url<'a>(
    raw: &str,
    public_base_urls: impl IntoIterator<Item = &'a str>,
    max_chars: usize,
) -> Result<String, Cow<'static, str>> {
    fn parse(raw: &str) -> Option<Url> {
        if raw.chars().any(|c| c.is_ascii_control()) {
            return None;
        }
        let parsed = Url::parse(raw).ok()?;
        (matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some())
            .then_some(parsed)
    }
    let (long_url, parsed) = if let Some(parsed) = parse(raw) {
        (raw.to_owned(), parsed)
    } else {
        let decoded = STANDARD
            .decode(raw)
            .ok()
            .and_then(|v| String::from_utf8(v).ok())
            .ok_or("invalid long URL; only HTTP and HTTPS are supported")?;
        let parsed =
            parse(&decoded).ok_or("invalid long URL; only HTTP and HTTPS are supported")?;
        (decoded, parsed)
    };
    if long_url.chars().count() > max_chars {
        return Err(format!("long URL exceeds {max_chars} characters").into());
    }
    for origin in public_base_urls {
        let public = Url::parse(origin).map_err(|_| "invalid service URL")?;
        if same_authority(&parsed, &public) {
            return Err("long URL must not point to this service".into());
        }
    }
    // URL serialization encodes Unicode and spaces into a valid Location header.
    Ok(parsed.into())
}

fn same_authority(left: &Url, right: &Url) -> bool {
    let host = |url: &Url| {
        url.host_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase()
    };
    host(left) == host(right) && left.port() == right.port()
}

fn random_short_key() -> Result<String, ()> {
    let mut random = [0u8; 16];
    let mut key = String::with_capacity(7);
    while key.len() < 7 {
        rand::rngs::OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| ())?;
        for &byte in &random {
            // 248 is a multiple of 62; rejection sampling avoids modulo bias.
            if byte < 248 {
                key.push(SHORT_KEY_ALPHABET[usize::from(byte % 62)] as char);
            }
            if key.len() == 7 {
                break;
            }
        }
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_MAX_LONG_URL_CHARS;

    #[test]
    fn short_keys_are_bounded_and_routes_reserved() {
        for key in ["a-z_09", "healthz", "readyz"] {
            assert!(validate_short_key(key).is_ok());
        }
        for key in [
            "",
            "a.b",
            "汉字",
            "short",
            "api",
            "admin",
            "abcdefghijklmnopqrstu",
        ] {
            assert!(
                validate_short_key(key).is_err(),
                "unexpected valid key: {key}"
            );
        }
    }

    #[test]
    fn urls_accept_http_and_legacy_base64_and_encode_unicode() {
        let base = "https://s.example";
        assert_eq!(
            normalize_long_url(
                "https://example.com/path?q=one",
                [base],
                DEFAULT_MAX_LONG_URL_CHARS
            )
            .unwrap(),
            "https://example.com/path?q=one"
        );
        let encoded = STANDARD.encode("https://example.com/订阅");
        assert_eq!(
            normalize_long_url(&encoded, [base], DEFAULT_MAX_LONG_URL_CHARS).unwrap(),
            "https://example.com/%E8%AE%A2%E9%98%85"
        );
        for raw in [
            "ftp://example.com",
            "javascript:alert(1)",
            "https://example.com/\r\nLocation:bad",
            "not-a-url",
        ] {
            assert!(normalize_long_url(raw, [base], DEFAULT_MAX_LONG_URL_CHARS).is_err());
        }
    }

    #[test]
    fn url_length_limit_counts_unicode_characters_after_base64_decoding() {
        let base = "https://s.example";
        let prefix = "https://example.com/?q=";
        let max_chars = 9000;
        let at_limit = format!("{prefix}{}", "😀".repeat(max_chars - prefix.len()));
        let over_limit = format!("{at_limit}😀");
        assert!(at_limit.len() > max_chars);
        for input in [at_limit.clone(), STANDARD.encode(&at_limit)] {
            let normalized = normalize_long_url(&input, [base], max_chars).unwrap();
            assert!(normalized.starts_with(prefix));
            assert!(normalized.ends_with("%F0%9F%98%80"));
            assert!(normalize_long_url(&input, [base], DEFAULT_MAX_LONG_URL_CHARS).is_err());
        }
        for input in [over_limit.clone(), STANDARD.encode(over_limit)] {
            assert_eq!(
                normalize_long_url(&input, [base], max_chars).unwrap_err(),
                "long URL exceeds 9000 characters"
            );
        }
    }

    #[test]
    fn self_references_match_case_default_ports_and_trailing_dot() {
        let base = "https://short.example";
        for raw in [
            "https://short.example/abc",
            "https://SHORT.EXAMPLE:443/abc",
            "http://short.example.:80/abc",
        ] {
            assert!(
                normalize_long_url(raw, [base], DEFAULT_MAX_LONG_URL_CHARS).is_err(),
                "accepted self reference {raw}"
            );
        }
        assert!(
            normalize_long_url(
                "https://short.example:8443/path",
                [base],
                DEFAULT_MAX_LONG_URL_CHARS
            )
            .is_ok()
        );
    }

    #[test]
    fn generated_keys_use_the_legacy_alphabet_and_length() {
        let a = random_short_key().unwrap();
        let b = random_short_key().unwrap();
        assert_eq!(a.len(), 7);
        assert!(a.bytes().all(|byte| SHORT_KEY_ALPHABET.contains(&byte)));
        assert_ne!(a, b);
    }

    #[test]
    fn authentication_accepts_bearer_or_api_key_without_logging_secrets() {
        let mut headers = HeaderMap::new();
        assert!(authorized(&headers, None));
        assert!(!authorized(&headers, Some("a-secret")));
        headers.insert("x-api-key", HeaderValue::from_static("a-secret"));
        assert!(authorized(&headers, Some("a-secret")));
        headers.insert("x-api-key", HeaderValue::from_static("bad"));
        assert!(!authorized(&headers, Some("a-secret")));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer a-secret"),
        );
        assert!(authorized(&headers, Some("a-secret")));
    }
    #[tokio::test]
    async fn head_errors_have_no_body() {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let app = Router::new()
            .fallback(not_found)
            .layer(middleware::from_fn(strip_head_body));
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri("/missing/path")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn cors_preflight_supports_head_and_authenticated_creation() {
        use tower::ServiceExt;
        let app = Router::new()
            .route("/short", post(|| async { "created" }))
            .layer(cors_layer("*"));
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/short")
                    .header(header::ORIGIN, "https://client.example")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(
                        header::ACCESS_CONTROL_REQUEST_HEADERS,
                        "content-type,authorization,x-api-key",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(response.status().is_success());
        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
                .to_str()
                .unwrap()
                .contains("HEAD")
        );
        assert!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .is_none()
        );
    }

    #[tokio::test]
    async fn cors_allowlist_does_not_authorize_unknown_origins() {
        use tower::ServiceExt;
        let app = Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(cors_layer("https://allowed.example"));
        let request = |origin: &'static str| {
            Request::builder()
                .uri("/")
                .header(header::ORIGIN, origin)
                .body(Body::empty())
                .unwrap()
        };
        let denied = app
            .clone()
            .oneshot(request("https://other.example"))
            .await
            .unwrap();
        assert!(
            denied
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        let allowed = app
            .oneshot(request("https://allowed.example"))
            .await
            .unwrap();
        assert_eq!(
            allowed.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://allowed.example"
        );
        assert!(
            allowed.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS]
                .to_str()
                .unwrap()
                .contains("location")
        );
    }

    #[tokio::test]
    async fn overload_is_bounded_and_returns_retry_after() {
        use tower::ServiceExt;
        let app =
            Router::new()
                .route("/", get(|| async { "ok" }))
                .layer(middleware::from_fn_with_state(
                    Admission {
                        permits: Arc::new(Semaphore::new(0)),
                        timeout: Duration::from_secs(1),
                    },
                    admit,
                ));
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    }
    #[tokio::test]
    async fn stalled_handlers_time_out() {
        use tower::ServiceExt;
        let app = Router::new()
            .route(
                "/",
                get(|| async { std::future::pending::<&'static str>().await }),
            )
            .layer(middleware::from_fn_with_state(
                Admission {
                    permits: Arc::new(Semaphore::new(1)),
                    timeout: Duration::from_millis(1),
                },
                admit,
            ));
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    }
    #[test]
    fn dynamic_public_base_uses_only_valid_host_and_ignores_forwarded_headers() {
        let config = Config::from_json_str("{}").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::HOST,
            HeaderValue::from_static("short.example:28765"),
        );
        headers.insert(
            "x-forwarded-host",
            HeaderValue::from_static("attacker.example"),
        );
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert_eq!(
            request_public_base(&config, &headers).unwrap(),
            "http://short.example:28765"
        );
        assert!(
            normalize_long_url(
                "http://short.example:28765/loop",
                [request_public_base(&config, &headers).unwrap().as_str()],
                config.max_long_url_chars
            )
            .is_err()
        );
        headers.insert(header::HOST, HeaderValue::from_static("[::1]:28765"));
        assert_eq!(
            request_public_base(&config, &headers).unwrap(),
            "http://[::1]:28765"
        );
        for host in [
            "",
            "user@short.example",
            "short.example/path",
            "short.example?x=1",
            "short.example:99999",
            "short.example:abc",
            "short.example:0",
            " short.example",
        ] {
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            assert!(
                request_public_base(&config, &headers).is_err(),
                "accepted {host}"
            );
        }
        headers.clear();
        assert!(request_public_base(&config, &headers).is_err());
        headers.append(header::HOST, HeaderValue::from_static("one.example"));
        headers.append(header::HOST, HeaderValue::from_static("two.example"));
        assert!(request_public_base(&config, &headers).is_err());
    }

    #[test]
    fn explicit_public_origin_overrides_request_host_and_retains_https() {
        let config =
            Config::from_json_str(r#"{"public_base_url":"https://short.example"}"#).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("localhost:28765"));
        assert_eq!(
            request_public_base(&config, &headers).unwrap(),
            "https://short.example"
        );
        assert_eq!(
            request_public_base(&config, &HeaderMap::new()).unwrap(),
            "https://short.example"
        );
    }

    #[tokio::test]
    async fn head_body_suppression_still_works_when_cors_is_disabled() {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let config = Config::from_json_str(r#"{"cors_enabled":false}"#).unwrap();
        let app = Router::new()
            .route(
                "/abc",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "https://example.com/config")],
                        "would be a body",
                    )
                }),
            )
            .layer(middleware::from_fn(strip_head_body));
        // This is the same conditional layering used by router().
        let app = if config.cors_enabled {
            app.layer(cors_layer(&config.cors_origins))
        } else {
            app
        };
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::HEAD)
                    .uri("/abc")
                    .header(header::ORIGIN, "https://client.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(
            response.headers()[header::LOCATION],
            "https://example.com/config"
        );
        assert!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
        assert!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .is_empty()
        );
    }
    #[test]
    fn configured_domains_match_request_authority_and_preserve_their_scheme() {
        let config =
            Config::from_json_str(r#"{"public_base_urls":["https://v1.mk","https://d1.mk"]}"#)
                .unwrap();
        for (host, expected) in [
            ("v1.mk", "https://v1.mk"),
            ("D1.MK.", "https://d1.mk"),
            ("d1.mk:443", "https://d1.mk"),
            ("unknown.example", "https://v1.mk"),
            ("d1.mk:444", "https://v1.mk"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            headers.insert(
                "x-forwarded-host",
                HeaderValue::from_static("attacker.example"),
            );
            assert_eq!(request_public_base(&config, &headers).unwrap(), expected);
        }
        assert_eq!(
            request_public_base(&config, &HeaderMap::new()).unwrap(),
            "https://v1.mk"
        );
        let config =
            Config::from_json_str(r#"{"public_base_urls":["https://v1.mk","http://d1.mk:80"]}"#)
                .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("D1.MK.:80"));
        assert_eq!(
            request_public_base(&config, &headers).unwrap(),
            "http://d1.mk"
        );
    }

    #[test]
    fn creation_rejects_self_references_to_every_configured_alias() {
        let config =
            Config::from_json_str(r#"{"public_base_urls":["https://v1.mk","https://d1.mk"]}"#)
                .unwrap();
        for target in [
            "https://v1.mk/existing",
            "https://d1.mk/existing",
            "http://D1.MK.:80/existing",
            "https://d1.mk:443/existing",
        ] {
            assert!(
                normalize_long_url(
                    target,
                    config.public_base_urls.iter().map(String::as_str),
                    config.max_long_url_chars
                )
                .is_err()
            );
        }
        assert!(
            normalize_long_url(
                "https://external.example/config",
                config.public_base_urls.iter().map(String::as_str),
                config.max_long_url_chars
            )
            .is_ok()
        );
        let encoded_alias = STANDARD.encode("https://d1.mk/existing");
        assert!(
            normalize_long_url(
                &encoded_alias,
                config.public_base_urls.iter().map(String::as_str),
                config.max_long_url_chars
            )
            .is_err()
        );
    }
}
