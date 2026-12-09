use clap::Parser;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fmt, fs,
    io::{self, Write},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};
use tracing_subscriber::EnvFilter;
use url::Url;

const DEFAULT_PORT: u16 = 28765;
const DEFAULT_REDIS_HOST: &str = "127.0.0.1";
const DEFAULT_REDIS_PORT: u16 = 6379;
const DEFAULT_LOG_FILTER: &str = "warn,linkvirel=info";
pub(crate) const DEFAULT_MAX_LONG_URL_CHARS: usize = 8192;

/// Validated runtime settings. Only the selected configuration file is authoritative.
#[derive(Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub public_base_urls: Vec<String>,
    pub redis_url: String,
    pub redis_db: u32,
    pub redis_connections: usize,
    pub redis_timeout_ms: u64,
    pub redis_max_inflight: usize,
    pub cache_capacity: u64,
    pub cache_ttl_secs: u64,
    pub negative_cache_ttl_ms: u64,
    pub short_ttl_secs: u64,
    pub max_long_url_chars: usize,
    pub redirect_status: u16,
    pub cors_enabled: bool,
    pub cors_origins: String,
    pub api_token: Option<String>,
    pub max_concurrent_requests: usize,
    pub request_timeout_secs: u64,
    pub log_filter: String,
}

pub struct LoadedConfig {
    pub config: Config,
    pub source: PathBuf,
    pub created: bool,
    pub init_only: bool,
    pub check_only: bool,
    pub healthcheck: bool,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("listen", &self.listen)
            .field("public_base_urls", &self.public_base_urls)
            .field("redis_url", &"[REDACTED]")
            .field("redis_db", &self.redis_db)
            .field("redis_connections", &self.redis_connections)
            .field("redis_timeout_ms", &self.redis_timeout_ms)
            .field("redis_max_inflight", &self.redis_max_inflight)
            .field("cache_capacity", &self.cache_capacity)
            .field("cache_ttl_secs", &self.cache_ttl_secs)
            .field("negative_cache_ttl_ms", &self.negative_cache_ttl_ms)
            .field("short_ttl_secs", &self.short_ttl_secs)
            .field("max_long_url_chars", &self.max_long_url_chars)
            .field("redirect_status", &self.redirect_status)
            .field("cors_enabled", &self.cors_enabled)
            .field("cors_origins", &self.cors_origins)
            .field("api_token", &self.api_token.as_ref().map(|_| "[REDACTED]"))
            .field("max_concurrent_requests", &self.max_concurrent_requests)
            .field("request_timeout_secs", &self.request_timeout_secs)
            .field("log_filter", &self.log_filter)
            .finish()
    }
}

#[derive(Parser)]
#[command(
    name = "Linkvirel",
    version,
    about = "Redis-native URL shortener with subscription-friendly HEAD redirects"
)]
struct Args {
    /// JSON file. Defaults to Linkvirel.json beside the executable, never the working directory.
    #[arg(long, conflicts_with = "env_file")]
    config: Option<PathBuf>,
    /// Docker mode: read only this dotenv file, without process-environment fallback.
    #[arg(long, conflicts_with_all = ["config", "init_config"])]
    env_file: Option<PathBuf>,
    /// Atomically create the default JSON template if absent, then exit.
    #[arg(long, conflicts_with_all = ["check_config", "healthcheck"])]
    init_config: bool,
    /// Validate the selected file and exit, without contacting Redis or creating files.
    #[arg(long, conflicts_with = "healthcheck")]
    check_config: bool,
    /// Check the local HTTP health endpoint using the selected file, then exit.
    #[arg(long)]
    healthcheck: bool,
}

/// Missing, null, and empty-string fields all use their documented defaults.
/// False and numeric zero remain real values and are subsequently validated.
fn empty_is_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() || value.as_str().is_some_and(|v| v.trim().is_empty()) {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    #[serde(default, deserialize_with = "empty_is_none")]
    cors_enabled: Option<bool>,
    // Migration input only; new templates use public_base_urls.
    #[serde(default, deserialize_with = "empty_is_none")]
    public_base_url: Option<String>,
    // Deliberately no empty-string coercion: this setting must be an array.
    #[serde(default)]
    public_base_urls: Option<Vec<String>>,
    #[serde(default, deserialize_with = "empty_is_none")]
    host: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    port: Option<u16>,
    // Migration input only; cannot be combined with nonempty split settings.
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_url: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_host: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_port: Option<u16>,
    // Credentials are literal: even leading/trailing spaces must be preserved.
    #[serde(default)]
    redis_password: Option<String>,
    #[serde(default)]
    redis_username: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_tls: Option<bool>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_db: Option<u32>,
    #[serde(default, deserialize_with = "empty_is_none")]
    api_token: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_connections: Option<usize>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redis_max_inflight: Option<usize>,
    #[serde(default, deserialize_with = "empty_is_none")]
    cache_capacity: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    cache_ttl_secs: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    negative_cache_ttl_ms: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    short_ttl_secs: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    max_long_url_chars: Option<usize>,
    #[serde(default, deserialize_with = "empty_is_none")]
    redirect_status: Option<u16>,
    #[serde(default, deserialize_with = "empty_is_none")]
    cors_origins: Option<String>,
    #[serde(default, deserialize_with = "empty_is_none")]
    max_concurrent_requests: Option<usize>,
    #[serde(default, deserialize_with = "empty_is_none")]
    request_timeout_secs: Option<u64>,
    #[serde(default, deserialize_with = "empty_is_none")]
    log_filter: Option<String>,
}

impl Config {
    pub fn load() -> Result<LoadedConfig, String> {
        let args = match Args::try_parse() {
            Ok(args) => args,
            Err(error)
                if matches!(
                    error.kind(),
                    clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
                ) =>
            {
                error.exit()
            }
            Err(error) => return Err(error.to_string()),
        };
        load_selected(args)
    }

    /// Parse the JSON schema without reading any environment variables.
    pub fn from_json_str(source: &str) -> Result<Self, String> {
        let file: FileConfig = serde_json::from_str(source).map_err(|error| {
            format!(
                "invalid JSON configuration at line {}, column {}: check syntax, field names, and types (values omitted)",
                error.line(), error.column()
            )
        })?;
        Self::from_file_config(file)
    }

    pub fn from_env_file(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read dotenv file {}: {error}", path.display()))?;
        Self::from_env_str(&text)
    }

    fn from_env_str(text: &str) -> Result<Self, String> {
        // dotenvy's substitution falls back to the process environment. Reject it
        // before parsing so the selected file remains the only source of values.
        reject_interpolation(text)?;
        let mut values = HashMap::new();
        for item in dotenvy::from_read_iter(text.as_bytes()) {
            let (key, value) = item
                .map_err(|_| "invalid dotenv syntax; check quotes and escapes (values omitted)")?;
            if values.insert(key.clone(), value).is_some() {
                return Err(format!("duplicate dotenv key: {key}"));
            }
        }
        for key in [
            "LINKVIREL_CORS_ENABLED",
            "LINKVIREL_PUBLIC_BASE_URLS",
            "LINKVIREL_REDIS_HOST",
            "LINKVIREL_REDIS_PORT",
            "LINKVIREL_REDIS_PASSWORD",
            "LINKVIREL_REDIS_DB",
            "LINKVIREL_PORT",
            "LINKVIREL_API_TOKEN",
        ] {
            if !values.contains_key(key) {
                return Err(format!("required dotenv key is missing: {key}"));
            }
        }
        if values
            .get("LINKVIREL_REDIS_HOST")
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err("LINKVIREL_REDIS_HOST must not be empty in Docker dotenv mode".into());
        }
        let mut object = Map::new();
        for (key, value) in values {
            let Some(field) = key.strip_prefix("LINKVIREL_") else {
                continue;
            };
            let field = field.to_ascii_lowercase();
            let parsed = if matches!(field.as_str(), "redis_password" | "redis_username") {
                Value::String(value)
            } else if field == "public_base_urls" {
                if value.trim().is_empty() {
                    Value::Array(Vec::new())
                } else {
                    serde_json::from_str::<Value>(&value).map_err(|_| "LINKVIREL_PUBLIC_BASE_URLS must be a JSON array; use single quotes around the whole array (values omitted)")?
                }
            } else if value.trim().is_empty() {
                Value::Null
            } else if matches!(
                field.as_str(),
                "public_base_url"
                    | "host"
                    | "redis_url"
                    | "redis_host"
                    | "api_token"
                    | "cors_origins"
                    | "log_filter"
            ) {
                Value::String(value)
            } else {
                serde_json::from_str::<Value>(&value).map_err(|_| {
                    format!("dotenv key {key} must contain a boolean or number; value omitted")
                })?
            };
            object.insert(field, parsed);
        }
        Self::from_json_str(&Value::Object(object).to_string())
    }

    /// Complete portable template; credentials are intentionally empty/default.
    pub fn example_json() -> String {
        let config = Self::from_json_str("{}").expect("built-in defaults are valid");
        let example = json!({
            "cors_enabled": config.cors_enabled,
            "public_base_urls": config.public_base_urls,
            "host": config.listen.ip().to_string(),
            "port": config.listen.port(),
            "redis_host": DEFAULT_REDIS_HOST,
            "redis_port": DEFAULT_REDIS_PORT,
            "redis_password": "",
            "redis_username": "",
            "redis_tls": false,
            "redis_db": config.redis_db,
            "api_token": "",
            "redis_connections": config.redis_connections,
            "redis_timeout_ms": config.redis_timeout_ms,
            "redis_max_inflight": config.redis_max_inflight,
            "cache_capacity": config.cache_capacity,
            "cache_ttl_secs": config.cache_ttl_secs,
            "negative_cache_ttl_ms": config.negative_cache_ttl_ms,
            "short_ttl_secs": config.short_ttl_secs,
            "max_long_url_chars": config.max_long_url_chars,
            "redirect_status": config.redirect_status,
            "cors_origins": config.cors_origins,
            "max_concurrent_requests": config.max_concurrent_requests,
            "request_timeout_secs": config.request_timeout_secs,
            "log_filter": config.log_filter,
        });
        format!(
            "{}\n",
            serde_json::to_string_pretty(&example).expect("template is JSON-serializable")
        )
    }

    fn from_file_config(file: FileConfig) -> Result<Self, String> {
        let host: IpAddr = file
            .host
            .unwrap_or_else(|| "0.0.0.0".into())
            .parse()
            .map_err(|_| "host must be an IPv4 or IPv6 address")?;
        let port = file.port.unwrap_or(DEFAULT_PORT);
        if port == 0 {
            return Err("port must be between 1 and 65535".into());
        }
        let mut public_base_urls = file.public_base_urls.unwrap_or_default();
        if let Some(legacy) = file.public_base_url {
            if !public_base_urls.is_empty() {
                return Err("public_base_url cannot be combined with nonempty public_base_urls; migrate to the array setting".into());
            }
            public_base_urls.push(legacy);
        }
        let mut normalized_origins = Vec::with_capacity(public_base_urls.len());
        for origin in public_base_urls {
            if origin.trim().is_empty() {
                return Err("public_base_urls entries must be nonempty HTTP(S) origins".into());
            }
            let origin = normalize_public_base(&origin)?;
            if !normalized_origins.contains(&origin) {
                normalized_origins.push(origin);
            }
        }
        let public_base_urls = normalized_origins;
        let redis_db = file.redis_db.unwrap_or(0);
        let mut redis = if let Some(legacy) = file.redis_url {
            if file.redis_host.is_some()
                || file.redis_port.is_some()
                || file.redis_tls.is_some()
                || file
                    .redis_password
                    .as_ref()
                    .is_some_and(|password| !password.is_empty())
                || file
                    .redis_username
                    .as_ref()
                    .is_some_and(|username| !username.is_empty())
            {
                return Err("redis_url cannot be combined with nonempty redis_host/redis_port/redis_password/redis_username/redis_tls; migrate to split settings".into());
            }
            let redis = Url::parse(&legacy).map_err(|_| "invalid legacy Redis URL")?;
            if !matches!(redis.scheme(), "redis" | "rediss")
                || redis.host_str().is_none()
                || redis.query().is_some()
                || redis.fragment().is_some()
            {
                return Err(
                    "legacy redis_url must use redis:// or rediss:// with a valid host".into(),
                );
            }
            let path = redis.path().trim_start_matches('/');
            if !path.is_empty() && path.parse::<u32>().is_err() {
                return Err("legacy Redis URL database path must be a non-negative integer".into());
            }
            redis
        } else {
            build_redis_url(
                file.redis_host.as_deref().unwrap_or(DEFAULT_REDIS_HOST),
                file.redis_port.unwrap_or(DEFAULT_REDIS_PORT),
                file.redis_username.as_deref().unwrap_or(""),
                file.redis_password.as_deref().unwrap_or(""),
                file.redis_tls.unwrap_or(false),
            )?
        };
        // The explicit logical DB remains authoritative, including its default 0.
        redis.set_path(&format!("/{redis_db}"));
        let redis_connections = file.redis_connections.unwrap_or(8);
        let redis_timeout_ms = file.redis_timeout_ms.unwrap_or(2000);
        let redis_max_inflight = file.redis_max_inflight.unwrap_or(4096);
        let cache_capacity = file.cache_capacity.unwrap_or(100_000);
        let cache_ttl_secs = file.cache_ttl_secs.unwrap_or(30);
        let negative_cache_ttl_ms = file.negative_cache_ttl_ms.unwrap_or(0);
        let short_ttl_secs = file.short_ttl_secs.unwrap_or(31_536_000);
        let max_long_url_chars = file
            .max_long_url_chars
            .unwrap_or(DEFAULT_MAX_LONG_URL_CHARS);
        let redirect_status = file.redirect_status.unwrap_or(302);
        let max_concurrent_requests = file.max_concurrent_requests.unwrap_or(16384);
        let request_timeout_secs = file.request_timeout_secs.unwrap_or(10);
        let log_filter = file.log_filter.unwrap_or_else(|| DEFAULT_LOG_FILTER.into());
        let cors_origins = normalize_origins(file.cors_origins.as_deref().unwrap_or("*"))?;
        if !(1..=128).contains(&redis_connections) {
            return Err("redis_connections must be between 1 and 128".into());
        }
        if !(1..=60_000).contains(&redis_timeout_ms) {
            return Err("redis_timeout_ms must be between 1 and 60000".into());
        }
        if !(1..=1_000_000).contains(&redis_max_inflight)
            || !(1..=1_000_000).contains(&max_concurrent_requests)
        {
            return Err("concurrency limits must be between 1 and 1000000".into());
        }
        if !(1..=300).contains(&request_timeout_secs) {
            return Err("request_timeout_secs must be between 1 and 300".into());
        }
        if cache_capacity > 0 && cache_ttl_secs == 0 {
            return Err("cache_ttl_secs must be positive when cache is enabled".into());
        }
        if cache_ttl_secs > 86_400 || negative_cache_ttl_ms > 60_000 {
            return Err("cache TTLs exceed their allowed maximums".into());
        }
        if !(1..=3_153_600_000).contains(&short_ttl_secs) {
            return Err("short_ttl_secs must be positive and at most 100 years".into());
        }
        if max_long_url_chars == 0 {
            return Err("max_long_url_chars must be a positive integer".into());
        }
        if !matches!(redirect_status, 301 | 302 | 307 | 308) {
            return Err("redirect_status must be 301, 302, 307, or 308".into());
        }
        let api_token = file.api_token;
        if api_token
            .as_ref()
            .is_some_and(|token| token.contains(['\r', '\n']))
        {
            return Err("API token must contain no line breaks".into());
        }
        EnvFilter::try_new(&log_filter).map_err(|_| "invalid log_filter")?;
        Ok(Self {
            listen: SocketAddr::new(host, port),
            public_base_urls,
            redis_url: redis.into(),
            redis_db,
            redis_connections,
            redis_timeout_ms,
            redis_max_inflight,
            cache_capacity,
            cache_ttl_secs,
            negative_cache_ttl_ms,
            short_ttl_secs,
            max_long_url_chars,
            redirect_status,
            cors_enabled: file.cors_enabled.unwrap_or(true),
            cors_origins,
            api_token,
            max_concurrent_requests,
            request_timeout_secs,
            log_filter,
        })
    }
}

fn build_redis_url(
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    tls: bool,
) -> Result<Url, String> {
    if host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || host.contains(['/', '?', '#', '@', '\\'])
    {
        return Err(
            "redis_host must contain a hostname or IP address without a scheme, port, or path"
                .into(),
        );
    }
    if port == 0 {
        return Err("redis_port must be between 1 and 65535".into());
    }
    let mut redis = Url::parse(if tls {
        "rediss://127.0.0.1"
    } else {
        "redis://127.0.0.1"
    })
    .expect("built-in Redis base URL is valid");
    let ip_host = if let Some(inner) = host.strip_prefix('[') {
        inner
            .strip_suffix(']')
            .ok_or("invalid redis_host IPv6 brackets")?
    } else {
        host
    };
    if let Ok(ip) = ip_host.parse::<IpAddr>() {
        redis
            .set_ip_host(ip)
            .map_err(|_| "invalid redis_host IP address")?;
    } else {
        if host.contains([':', '[', ']', '%']) {
            return Err("redis_host must not include a port or malformed IP address".into());
        }
        redis
            .set_host(Some(host))
            .map_err(|_| "invalid redis_host")?;
    }
    redis
        .set_port(Some(port))
        .map_err(|_| "invalid redis_port")?;
    // Url's userinfo setters escape delimiters but intentionally preserve '%'.
    // Escape literal percent first so redis-rs decodes credentials exactly once.
    redis
        .set_username(&username.replace('%', "%25"))
        .map_err(|_| "invalid Redis username")?;
    if !password.is_empty() {
        redis
            .set_password(Some(&password.replace('%', "%25")))
            .map_err(|_| "invalid Redis password")?;
    }
    Ok(redis)
}

fn normalize_public_base(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let mut public =
        Url::parse(raw).map_err(|_| "public_base_urls entries must be absolute HTTP(S) origins")?;
    if !matches!(public.scheme(), "http" | "https")
        || public.host_str().is_none()
        || !public.username().is_empty()
        || public.password().is_some()
        || public.query().is_some()
        || public.fragment().is_some()
        || public.path() != "/"
    {
        return Err(
            "public_base_urls entries must contain only an HTTP(S) scheme, host, and optional port"
                .into(),
        );
    }
    let normalized_host = public
        .host_str()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    public
        .set_host(Some(&normalized_host))
        .map_err(|_| "invalid public origin host")?;
    public.set_path("");
    Ok(public.as_str().trim_end_matches('/').to_owned())
}

fn load_selected(args: Args) -> Result<LoadedConfig, String> {
    if let Some(path) = args.env_file {
        let source = absolute_path(&path)?;
        let config = Config::from_env_file(&source)?;
        return Ok(LoadedConfig {
            config,
            source,
            created: false,
            init_only: false,
            check_only: args.check_config,
            healthcheck: args.healthcheck,
        });
    }
    let source = match args.config {
        Some(path) => absolute_path(&path)?,
        None => default_path_for(
            &std::env::current_exe()
                .map_err(|error| format!("cannot locate executable: {error}"))?,
        )?,
    };
    let (config, created) = load_json_file(&source, !args.check_config && !args.healthcheck)?;
    Ok(LoadedConfig {
        config,
        source,
        created,
        init_only: args.init_config,
        check_only: args.check_config,
        healthcheck: args.healthcheck,
    })
}

fn absolute_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| format!("cannot determine working directory: {error}"))
    }
}

fn default_path_for(executable: &Path) -> Result<PathBuf, String> {
    executable
        .parent()
        .map(|parent| parent.join("Linkvirel.json"))
        .ok_or_else(|| "cannot find executable directory".into())
}

fn load_json_file(path: &Path, create: bool) -> Result<(Config, bool), String> {
    match fs::read_to_string(path) {
        Ok(text) => return Config::from_json_str(&text).map(|config| (config, false)),
        Err(error) if error.kind() == io::ErrorKind::NotFound && create => {}
        Err(error) => {
            return Err(format!(
                "cannot read JSON configuration {}: {error}",
                path.display()
            ));
        }
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("cannot prepare configuration template: {error}"))?;
    temporary
        .write_all(Config::example_json().as_bytes())
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|error| format!("cannot write configuration template: {error}"))?;
    let created = match temporary.persist_noclobber(path) {
        Ok(_) => true,
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            return Err(format!(
                "cannot publish configuration template: {}",
                error.error
            ));
        }
    };
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read generated configuration: {error}"))?;
    Config::from_json_str(&text).map(|config| (config, created))
}

/// Reject dotenv expansion without ever reading or modifying the process environment.
/// Single-quoted values and escaped dollars remain literal, including passwords.
fn reject_interpolation(text: &str) -> Result<(), String> {
    let mut single = false;
    let mut double = false;
    let mut escaped = false;
    let mut comment = false;
    let mut previous_whitespace = true;
    for character in text.chars() {
        if comment {
            if character == '\n' {
                comment = false;
                previous_whitespace = true;
            }
            continue;
        }
        if escaped {
            escaped = false;
            previous_whitespace = character.is_whitespace();
            continue;
        }
        if character == '\\' && !single {
            escaped = true;
            continue;
        }
        if character == '\'' && !double {
            single = !single;
        } else if character == '"' && !single {
            double = !double;
        } else if character == '#' && !single && !double && previous_whitespace {
            comment = true;
        } else if character == '$' && !single {
            return Err("dotenv variable interpolation is disabled; single-quote values containing $ or escape it as \\$ (values omitted)".into());
        }
        previous_whitespace = character.is_whitespace();
    }
    Ok(())
}

fn normalize_origins(raw: &str) -> Result<String, String> {
    if raw.trim() == "*" {
        return Ok("*".into());
    }
    let mut origins = Vec::new();
    for candidate in raw.split(',').map(str::trim) {
        let origin = Url::parse(candidate)
            .map_err(|_| "cors_origins must be * or comma-separated HTTP(S) origins")?;
        if !matches!(origin.scheme(), "http" | "https")
            || origin.host_str().is_none()
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.path() != "/"
            || origin.query().is_some()
            || origin.fragment().is_some()
        {
            return Err(
                "each CORS origin must contain only a scheme, host, and optional port".into(),
            );
        }
        let value = origin.origin().ascii_serialization();
        if !origins.contains(&value) {
            origins.push(value);
        }
    }
    if origins.is_empty() {
        return Err("cors_origins cannot be empty".into());
    }
    Ok(origins.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_text(redis_host: &str) -> String {
        format!(
            "LINKVIREL_CORS_ENABLED=\nLINKVIREL_PUBLIC_BASE_URLS=\nLINKVIREL_REDIS_HOST={redis_host}\nLINKVIREL_REDIS_PORT=\nLINKVIREL_REDIS_PASSWORD=\nLINKVIREL_REDIS_DB=\nLINKVIREL_PORT=\nLINKVIREL_API_TOKEN=\n"
        )
    }

    #[test]
    fn defaults_are_port_28765_cors_on_dynamic_host_db_zero_and_no_auth() {
        let config = Config::from_json_str("{}").unwrap();
        assert_eq!(config.listen, "0.0.0.0:28765".parse().unwrap());
        assert!(config.cors_enabled);
        assert!(config.public_base_urls.is_empty());
        assert_eq!(config.redis_db, 0);
        assert_eq!(config.redis_url, "redis://127.0.0.1:6379/0");
        assert!(config.api_token.is_none());
        assert_eq!(config.log_filter, DEFAULT_LOG_FILTER);
    }

    #[test]
    fn missing_null_and_empty_fields_default_but_false_and_zero_are_real() {
        let config = Config::from_json_str(r#"{"cors_enabled":false,"port":"","redis_db":null,"public_base_url":"","api_token":""}"#).unwrap();
        assert!(!config.cors_enabled);
        assert_eq!(config.listen.port(), DEFAULT_PORT);
        assert!(config.api_token.is_none());
        assert!(Config::from_json_str(r#"{"port":0}"#).is_err());
        assert!(Config::from_json_str(r#"{"cors_enabled":0}"#).is_err());
        assert!(Config::from_json_str(r#"{"cache_capacity":0,"cache_ttl_secs":0}"#).is_ok());
    }

    #[test]
    fn long_url_limit_defaults_and_accepts_positive_integers_in_both_formats() {
        for json in [
            "{}",
            r#"{"max_long_url_chars":null}"#,
            r#"{"max_long_url_chars":""}"#,
        ] {
            assert_eq!(
                Config::from_json_str(json).unwrap().max_long_url_chars,
                DEFAULT_MAX_LONG_URL_CHARS
            );
        }
        let dotenv = env_text("localhost");
        for setting in ["", "LINKVIREL_MAX_LONG_URL_CHARS=\n"] {
            assert_eq!(
                Config::from_env_str(&format!("{dotenv}{setting}"))
                    .unwrap()
                    .max_long_url_chars,
                DEFAULT_MAX_LONG_URL_CHARS
            );
        }
        for limit in [1, 32_768] {
            let json = json!({ "max_long_url_chars": limit }).to_string();
            assert_eq!(
                Config::from_json_str(&json).unwrap().max_long_url_chars,
                limit
            );
            assert_eq!(
                Config::from_env_str(&format!("{dotenv}LINKVIREL_MAX_LONG_URL_CHARS={limit}\n"))
                    .unwrap()
                    .max_long_url_chars,
                limit
            );
        }
        for value in ["0", "-1", "2.5", r#""32768""#, "true"] {
            let json = format!(r#"{{"max_long_url_chars":{value}}}"#);
            assert!(Config::from_json_str(&json).is_err(), "accepted {json}");
        }
        for value in ["0", "-1", "2.5", "invalid", "true"] {
            let text = format!("{dotenv}LINKVIREL_MAX_LONG_URL_CHARS={value}\n");
            assert!(Config::from_env_str(&text).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn db_is_authoritative_including_default_zero_and_secrets_are_redacted() {
        let config = Config::from_json_str(r#"{"redis_url":"rediss://alice:p%40ss@localhost:6380/7","redis_db":"","api_token":" exact-token "}"#).unwrap();
        assert_eq!(config.redis_url, "rediss://alice:p%40ss@localhost:6380/0");
        assert_eq!(config.api_token.as_deref(), Some(" exact-token "));
        assert!(!format!("{config:?}").contains("p%40ss"));
        assert!(!format!("{config:?}").contains("exact-token"));
        let config =
            Config::from_json_str(r#"{"redis_url":"redis://localhost/7","redis_db":3}"#).unwrap();
        assert_eq!(config.redis_url, "redis://localhost/3");
    }

    #[test]
    fn unknown_keys_invalid_limits_and_wrong_types_are_rejected() {
        for source in [
            r#"{"redis_bd":3}"#,
            r#"{"redis_connections":0}"#,
            r#"{"redis_db":-1}"#,
            r#"{"port":65536}"#,
            r#"{"redirect_status":200}"#,
            r#"{"redis_max_inflight":1000001}"#,
            r#"{"host":"not-an-ip"}"#,
            r#"{"api_token":"secret\r\n"}"#,
            r#"{"public_base_url":"https://example.com/path"}"#,
        ] {
            assert!(Config::from_json_str(source).is_err(), "accepted {source}");
        }
        assert!(Config::from_json_str(r#"{"cors_origins":"*,https://example.com"}"#).is_err());
    }

    #[test]
    fn json_template_roundtrips_and_business_cli_flags_are_not_accepted() {
        Config::from_json_str(&Config::example_json()).unwrap();
        assert!(Args::try_parse_from(["Linkvirel", "--redis-db", "3"]).is_err());
        assert!(
            Args::try_parse_from(["Linkvirel", "--config", "a.json", "--env-file", ".env"])
                .is_err()
        );
        assert!(
            Args::try_parse_from(["Linkvirel", "--init-config", "--env-file", ".env"]).is_err()
        );
    }

    #[test]
    fn file_location_depends_on_executable_not_working_directory() {
        assert_eq!(
            default_path_for(Path::new("/opt/Linkvirel/bin/Linkvirel")).unwrap(),
            Path::new("/opt/Linkvirel/bin/Linkvirel.json")
        );
    }

    #[test]
    fn invalid_existing_files_are_never_overwritten_and_check_does_not_create() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Linkvirel.json");
        fs::write(&path, "{ invalid secret: 'stay here'").unwrap();
        assert!(load_json_file(&path, true).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{ invalid secret: 'stay here'"
        );
        let missing = directory.path().join("absent.json");
        assert!(load_json_file(&missing, false).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn concurrent_creation_publishes_only_a_complete_template_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Linkvirel.json");
        let created: usize = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..16)
                .map(|_| {
                    let path = &path;
                    scope.spawn(move || {
                        let (config, created) = load_json_file(path, true).unwrap();
                        assert_eq!(config.listen.port(), DEFAULT_PORT);
                        usize::from(created)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .sum()
        });
        assert_eq!(created, 1);
        Config::from_json_str(&fs::read_to_string(path).unwrap()).unwrap();
    }

    #[test]
    fn docker_requires_its_file_and_all_eight_core_keys() {
        let directory = tempfile::tempdir().unwrap();
        assert!(Config::from_env_file(&directory.path().join(".env")).is_err());
        let text = env_text("localhost");
        let config = Config::from_env_str(&text).unwrap();
        assert_eq!(config.listen.port(), DEFAULT_PORT);
        assert!(config.cors_enabled);
        assert_eq!(config.redis_db, 0);
        for key in [
            "LINKVIREL_CORS_ENABLED",
            "LINKVIREL_PUBLIC_BASE_URLS",
            "LINKVIREL_REDIS_HOST",
            "LINKVIREL_REDIS_PORT",
            "LINKVIREL_REDIS_PASSWORD",
            "LINKVIREL_REDIS_DB",
            "LINKVIREL_PORT",
            "LINKVIREL_API_TOKEN",
        ] {
            let missing = text
                .lines()
                .filter(|line| !line.starts_with(&format!("{key}=")))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(Config::from_env_str(&missing).unwrap_err().contains(key));
        }
        assert!(Config::from_env_str(&env_text("")).is_err());
        assert!(
            !Config::from_env_str(
                &text.replace("LINKVIREL_CORS_ENABLED=", "LINKVIREL_CORS_ENABLED=false")
            )
            .unwrap()
            .cors_enabled
        );
    }

    #[test]
    fn dotenv_does_not_expand_host_environment_and_keeps_literal_dollars() {
        use redis::IntoConnectionInfo;
        let interpolated = env_text("$PRIVATE_REDIS_HOST");
        let error = Config::from_env_str(&interpolated).unwrap_err();
        assert!(!error.contains("PRIVATE_REDIS_HOST"));
        for password in ["'p$a$$'", "p\\$a\\$\\$"] {
            let text = env_text("localhost").replace(
                "LINKVIREL_REDIS_PASSWORD=",
                &format!("LINKVIREL_REDIS_PASSWORD={password}"),
            );
            let config = Config::from_env_str(&text).unwrap();
            let connection = config.redis_url.as_str().into_connection_info().unwrap();
            assert_eq!(connection.redis_settings().password(), Some("p$a$$"));
        }
        let text = env_text("localhost").replace(
            "LINKVIREL_API_TOKEN=",
            "LINKVIREL_API_TOKEN='literal$token'",
        );
        assert_eq!(
            Config::from_env_str(&text).unwrap().api_token.as_deref(),
            Some("literal$token")
        );
    }
    #[test]
    fn malformed_config_errors_do_not_echo_credentials_or_tokens() {
        for source in [
            r#"{"api_token":123456789}"#,
            r#"{"cors_enabled":"highly-private-token"}"#,
            r#"{"redis_url": "redis://:private-password@localhost", bad}"#,
        ] {
            let error = Config::from_json_str(source).unwrap_err();
            assert!(!error.contains("123456789"));
            assert!(!error.contains("highly-private-token"));
            assert!(!error.contains("private-password"));
            assert!(error.contains("values omitted"));
        }
        let error = Config::from_env_str(&env_text("'private-password")).unwrap_err();
        assert!(!error.contains("private-password"));
    }
    #[test]
    fn canonical_template_uses_plural_domains_and_split_redis_only() {
        let template: Value = serde_json::from_str(&Config::example_json()).unwrap();
        assert_eq!(template["public_base_urls"], json!([]));
        assert_eq!(template["redis_host"], DEFAULT_REDIS_HOST);
        assert_eq!(template["redis_port"], DEFAULT_REDIS_PORT);
        assert_eq!(template["redis_password"], "");
        assert_eq!(template["max_long_url_chars"], DEFAULT_MAX_LONG_URL_CHARS);
        assert!(template.get("public_base_url").is_none());
        assert!(template.get("redis_url").is_none());
    }

    #[test]
    fn plural_domains_are_arrays_normalized_and_deduplicated_in_order() {
        let config = Config::from_json_str(r#"{"public_base_urls":["https://V1.MK.:443/","https://v1.mk","https://D1.MK","http://v1.mk:80"]}"#).unwrap();
        assert_eq!(
            config.public_base_urls,
            ["https://v1.mk", "https://d1.mk", "http://v1.mk"]
        );
        for source in [
            r#"{"public_base_urls":""}"#,
            r#"{"public_base_urls":"https://v1.mk"}"#,
            r#"{"public_base_urls":false}"#,
            r#"{"public_base_urls":{}}"#,
            r#"{"public_base_urls":[""]}"#,
            r#"{"public_base_urls":[1]}"#,
            r#"{"public_base_urls":["https://v1.mk/path"]}"#,
        ] {
            assert!(Config::from_json_str(source).is_err());
        }
        assert!(
            Config::from_json_str(r#"{"public_base_urls":null}"#)
                .unwrap()
                .public_base_urls
                .is_empty()
        );
    }

    #[test]
    fn legacy_fields_migrate_without_ambiguous_precedence() {
        let old = Config::from_json_str(r#"{"public_base_url":"https://v1.mk","redis_url":"redis://localhost:6380/7","redis_db":3}"#).unwrap();
        assert_eq!(old.public_base_urls, ["https://v1.mk"]);
        assert_eq!(old.redis_url, "redis://localhost:6380/3");
        assert!(
            Config::from_json_str(
                r#"{"public_base_url":"https://v1.mk","public_base_urls":["https://d1.mk"]}"#
            )
            .is_err()
        );
        let new = Config::from_json_str(r#"{"public_base_url":"","public_base_urls":["https://d1.mk"],"redis_url":"","redis_host":"localhost","redis_port":6380}"#).unwrap();
        assert_eq!(new.public_base_urls, ["https://d1.mk"]);
        assert_eq!(new.redis_url, "redis://localhost:6380/0");
        for extra in [
            json!({"redis_host":"localhost"}),
            json!({"redis_port":6379}),
            json!({"redis_password":"secret"}),
            json!({"redis_username":"user"}),
            json!({"redis_tls":false}),
        ] {
            let mut source = extra;
            source["redis_url"] = json!("redis://localhost");
            assert!(Config::from_json_str(&source.to_string()).is_err());
        }
        assert!(Config::from_json_str(r#"{"redis_url":"redis://localhost","redis_host":"","redis_port":null,"redis_password":"","redis_username":"","redis_tls":null}"#).is_ok());
    }

    #[test]
    fn split_redis_credentials_roundtrip_delimiters_percent_and_whitespace() {
        use redis::IntoConnectionInfo;
        for password in [
            "p@:/%?#$secret",
            "before%40after",
            " leading and trailing ",
            " ",
            "中文密码@%",
        ] {
            let username = "acl@:/%?#$user";
            let source = json!({"redis_host":"localhost","redis_port":6380,"redis_password":password,"redis_username":username,"redis_tls":true,"redis_db":4});
            let config = Config::from_json_str(&source.to_string()).unwrap();
            let connection = config.redis_url.as_str().into_connection_info().unwrap();
            assert_eq!(connection.redis_settings().password(), Some(password));
            assert_eq!(connection.redis_settings().username(), Some(username));
            assert_eq!(connection.redis_settings().db(), 4);
            let parsed = Url::parse(&config.redis_url).unwrap();
            assert_eq!(parsed.scheme(), "rediss");
            assert_eq!(parsed.port(), Some(6380));
        }
        let config = Config::from_json_str(r#"{"redis_password":""}"#).unwrap();
        let connection = config.redis_url.as_str().into_connection_info().unwrap();
        assert_eq!(connection.redis_settings().password(), None);
        let config = Config::from_json_str(r#"{"redis_host":"::1","redis_db":2}"#).unwrap();
        assert_eq!(config.redis_url, "redis://[::1]:6379/2");
        for source in [
            r#"{"redis_port":0}"#,
            r#"{"redis_port":65536}"#,
            r#"{"redis_host":"redis://localhost"}"#,
            r#"{"redis_host":"localhost/path"}"#,
            r#"{"redis_host":"localhost:6380"}"#,
        ] {
            assert!(
                Config::from_json_str(source).is_err(),
                "accepted invalid Redis configuration"
            );
        }
    }

    #[test]
    fn docker_plural_array_and_split_secrets_are_parsed_literally() {
        use redis::IntoConnectionInfo;
        let text = env_text("localhost")
            .replace(
                "LINKVIREL_PUBLIC_BASE_URLS=",
                r#"LINKVIREL_PUBLIC_BASE_URLS='["https://v1.mk","https://d1.mk"]'"#,
            )
            .replace(
                "LINKVIREL_REDIS_PASSWORD=",
                "LINKVIREL_REDIS_PASSWORD=' p@:/%?#$secret '",
            );
        let config = Config::from_env_str(&text).unwrap();
        assert_eq!(config.public_base_urls, ["https://v1.mk", "https://d1.mk"]);
        let connection = config.redis_url.as_str().into_connection_info().unwrap();
        assert_eq!(
            connection.redis_settings().password(),
            Some(" p@:/%?#$secret ")
        );
    }
}
