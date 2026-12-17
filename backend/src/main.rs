use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, jwk::JwkSet};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::RwLock;
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};

const COOKIE: &str = "__Host-sid";
const SESSION_SECS: i64 = 30 * 24 * 3600;
const MAX_PNG_BYTES: usize = 300 * 1024;
const MAX_SIGS_PER_USER: i64 = 20;
const WRITES_PER_MINUTE: u32 = 30; // per client IP, for POST/DELETE

/// Content-Security-Policy; AdSense hosts are only allowed when ads are configured.
fn csp(ads: bool) -> String {
    let (script, frame, connect, img, font) = if ads {
        (
            " https://pagead2.googlesyndication.com https://*.googlesyndication.com https://partner.googleadservices.com \
https://www.googletagservices.com https://adservice.google.com https://*.adtrafficquality.google \
https://fundingchoicesmessages.google.com https://www.google.com https://www.gstatic.com",
            " https://*.googlesyndication.com https://*.doubleclick.net https://www.google.com \
https://*.adtrafficquality.google https://fundingchoicesmessages.google.com",
            " https://*.googlesyndication.com https://*.doubleclick.net https://*.adtrafficquality.google \
https://fundingchoicesmessages.google.com https://www.google.com",
            " https:", // ad creatives load images from many hosts
            " https://fonts.gstatic.com",
        )
    } else {
        ("", "", "", " https://*.googleusercontent.com", "")
    };
    format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' https://accounts.google.com/gsi/client{script}; worker-src 'self'; \
frame-src https://accounts.google.com/gsi/{frame}; connect-src 'self' https://accounts.google.com/gsi/{connect}; \
style-src 'self' 'unsafe-inline' https://accounts.google.com/gsi/style https://fonts.googleapis.com; font-src 'self'{font}; \
img-src 'self' data: blob:{img}; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"
    )
}

#[derive(Serialize, Clone)]
struct Ads {
    client: String, // ca-pub-XXXXXXXXXXXXXXXX
    slot: String,   // display ad unit id
}

/// Reads optional AdSense config; both values must be present and well-formed, or ads stay off.
fn parse_ads(client: Option<String>, slot: Option<String>) -> Result<Option<Ads>, String> {
    match (client.filter(|c| !c.is_empty()), slot.filter(|s| !s.is_empty())) {
        (None, None) => Ok(None),
        (Some(client), Some(slot)) => {
            let pub_ok = client.strip_prefix("ca-pub-").is_some_and(|d| d.len() == 16 && d.bytes().all(|b| b.is_ascii_digit()));
            if !pub_ok || slot.is_empty() || !slot.bytes().all(|b| b.is_ascii_digit()) {
                return Err("ADSENSE_CLIENT must look like ca-pub-<16 digits> and ADSENSE_SLOT must be digits".into());
            }
            Ok(Some(Ads { client, slot }))
        }
        _ => Err("set both ADSENSE_CLIENT and ADSENSE_SLOT, or neither".into()),
    }
}

struct AppState {
    // shortcut: one SQLite connection behind a mutex, fine for a small site; move to a pool if traffic grows.
    db: Mutex<Connection>,
    client_id: String,
    ads: Option<Ads>,
    http: reqwest::Client,
    jwks: RwLock<Option<(JwkSet, Instant)>>,
    limiter: Mutex<Limiter>,
}

/// Fixed one-minute window of write requests per client IP.
#[derive(Default)]
struct Limiter {
    minute: u64,
    hits: HashMap<String, u32>,
}

impl Limiter {
    fn allow(&mut self, ip: &str, minute: u64) -> bool {
        if self.minute != minute {
            self.minute = minute;
            self.hits.clear(); // keeps memory bounded to one minute of clients
        }
        let n = self.hits.entry(ip.to_string()).or_insert(0);
        *n += 1;
        *n <= WRITES_PER_MINUTE
    }
}

async fn rate_limit(State(st): State<St>, req: Request, next: Next) -> Response {
    if req.method() == Method::GET || req.method() == Method::HEAD {
        return next.run(req).await;
    }
    // The port only listens on 127.0.0.1 behind the Cloudflare tunnel, so CF-Connecting-IP is set by Cloudflare.
    let ip = req.headers().get("cf-connecting-ip").and_then(|v| v.to_str().ok()).unwrap_or("local").to_string();
    if !st.limiter.lock().unwrap().allow(&ip, now() as u64 / 60) {
        return (StatusCode::TOO_MANY_REQUESTS, "too many requests, try again in a minute").into_response();
    }
    next.run(req).await
}
type St = Arc<AppState>;
type R<T> = Result<T, (StatusCode, &'static str)>;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}
fn ise<E: std::fmt::Display>(e: E) -> (StatusCode, &'static str) {
    eprintln!("internal error: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
}
fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Logged-in user id, resolved from the session cookie.
struct User(i64);

impl FromRequestParts<St> for User {
    type Rejection = (StatusCode, &'static str);
    async fn from_request_parts(parts: &mut Parts, st: &St) -> R<Self> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(COOKIE).ok_or((StatusCode::UNAUTHORIZED, "not logged in"))?;
        let db = st.db.lock().unwrap();
        db.query_row(
            "SELECT user_id FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
            params![hash(token.value()), now()],
            |r| r.get(0),
        )
        .optional()
        .map_err(ise)?
        .map(User)
        .ok_or((StatusCode::UNAUTHORIZED, "not logged in"))
    }
}

impl axum::extract::OptionalFromRequestParts<St> for User {
    type Rejection = (StatusCode, &'static str);
    async fn from_request_parts(parts: &mut Parts, st: &St) -> R<Option<Self>> {
        match <User as FromRequestParts<St>>::from_request_parts(parts, st).await {
            Ok(u) => Ok(Some(u)),
            Err((StatusCode::UNAUTHORIZED, _)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[derive(Deserialize)]
struct GoogleClaims {
    sub: String,
    email: String,
    #[serde(default)]
    email_verified: bool,
    name: Option<String>,
    picture: Option<String>,
}

async fn google_key(st: &AppState, kid: &str, force: bool) -> R<Option<DecodingKey>> {
    if !force {
        if let Some((set, at)) = st.jwks.read().await.as_ref() {
            if at.elapsed() < Duration::from_secs(3600) {
                return set.find(kid).map(DecodingKey::from_jwk).transpose().map_err(ise);
            }
        }
    }
    let set: JwkSet = st
        .http
        .get("https://www.googleapis.com/oauth2/v3/certs")
        .send()
        .await
        .map_err(ise)?
        .json()
        .await
        .map_err(ise)?;
    let key = set.find(kid).map(DecodingKey::from_jwk).transpose().map_err(ise);
    *st.jwks.write().await = Some((set, Instant::now()));
    key
}

/// Verifies a Google ID token: signature (Google JWKS), audience, issuer, expiry, verified email.
async fn verify_google(st: &AppState, token: &str) -> R<GoogleClaims> {
    let bad = (StatusCode::UNAUTHORIZED, "invalid google token");
    let kid = jsonwebtoken::decode_header(token).map_err(|_| bad)?.kid.ok_or(bad)?;
    let key = match google_key(st, &kid, false).await? {
        Some(k) => k,
        None => google_key(st, &kid, true).await?.ok_or(bad)?, // Google rotated keys
    };
    let mut v = Validation::new(Algorithm::RS256);
    v.set_audience(&[&st.client_id]);
    v.set_issuer(&["accounts.google.com", "https://accounts.google.com"]);
    let claims = jsonwebtoken::decode::<GoogleClaims>(token, &key, &v).map_err(|_| bad)?.claims;
    if !claims.email_verified {
        return Err(bad);
    }
    Ok(claims)
}

async fn me(State(st): State<St>, user: Option<User>) -> R<Json<Value>> {
    let profile = match user {
        None => Value::Null,
        Some(User(id)) => {
            let db = st.db.lock().unwrap();
            db.query_row("SELECT email, name, picture FROM users WHERE id = ?1", [id], |r| {
                Ok(json!({"email": r.get::<_, String>(0)?, "name": r.get::<_, Option<String>>(1)?, "picture": r.get::<_, Option<String>>(2)?}))
            })
            .map_err(ise)?
        }
    };
    Ok(Json(json!({"user": profile, "google_client_id": st.client_id, "ads": st.ads})))
}

#[derive(Deserialize)]
struct LoginReq {
    credential: String,
}

async fn login(State(st): State<St>, jar: CookieJar, Json(req): Json<LoginReq>) -> R<(CookieJar, StatusCode)> {
    let c = verify_google(&st, &req.credential).await?;
    let token = hex::encode(rand::random::<[u8; 32]>());
    {
        let db = st.db.lock().unwrap();
        let uid: i64 = db
            .query_row(
                "INSERT INTO users (google_sub, email, name, picture) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(google_sub) DO UPDATE SET email = excluded.email, name = excluded.name, picture = excluded.picture
                 RETURNING id",
                params![c.sub, c.email, c.name, c.picture],
                |r| r.get(0),
            )
            .map_err(ise)?;
        db.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now()]).map_err(ise)?;
        db.execute(
            "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?1, ?2, ?3)",
            params![hash(&token), uid, now() + SESSION_SECS],
        )
        .map_err(ise)?;
    }
    let cookie = Cookie::build((COOKIE, token))
        .path("/")
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Strict) // cross-site requests never carry the session: CSRF protection
        .max_age(time::Duration::seconds(SESSION_SECS));
    Ok((jar.add(cookie), StatusCode::NO_CONTENT))
}

async fn logout(State(st): State<St>, jar: CookieJar) -> R<(CookieJar, StatusCode)> {
    if let Some(c) = jar.get(COOKIE) {
        st.db.lock().unwrap().execute("DELETE FROM sessions WHERE token_hash = ?1", [hash(c.value())]).map_err(ise)?;
    }
    Ok((jar.remove(Cookie::build(COOKIE).path("/")), StatusCode::NO_CONTENT))
}

#[derive(Serialize)]
struct Sig {
    id: i64,
    created_at: i64,
    data_url: String,
}

async fn list_sigs(State(st): State<St>, User(uid): User) -> R<Json<Vec<Sig>>> {
    let db = st.db.lock().unwrap();
    let mut q = db
        .prepare("SELECT id, created_at, png FROM signatures WHERE user_id = ?1 ORDER BY id DESC")
        .map_err(ise)?;
    let rows = q
        .query_map([uid], |r| {
            Ok(Sig {
                id: r.get(0)?,
                created_at: r.get(1)?,
                data_url: format!("data:image/png;base64,{}", B64.encode(r.get::<_, Vec<u8>>(2)?)),
            })
        })
        .map_err(ise)?
        .collect::<Result<_, _>>()
        .map_err(ise)?;
    Ok(Json(rows))
}

/// Accepts a PNG as a data URL or bare base64; rejects anything that is not a PNG or too large.
fn parse_png(input: &str) -> R<Vec<u8>> {
    let b64 = input.strip_prefix("data:image/png;base64,").unwrap_or(input);
    if b64.len() > MAX_PNG_BYTES * 4 / 3 + 4 {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "signature too large"));
    }
    let bytes = B64.decode(b64).map_err(|_| (StatusCode::BAD_REQUEST, "invalid base64"))?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err((StatusCode::BAD_REQUEST, "not a png"));
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct SaveReq {
    png: String,
}

async fn save_sig(State(st): State<St>, User(uid): User, Json(req): Json<SaveReq>) -> R<(StatusCode, Json<Value>)> {
    let png = parse_png(&req.png)?;
    let db = st.db.lock().unwrap();
    let count: i64 = db.query_row("SELECT COUNT(*) FROM signatures WHERE user_id = ?1", [uid], |r| r.get(0)).map_err(ise)?;
    if count >= MAX_SIGS_PER_USER {
        return Err((StatusCode::CONFLICT, "signature limit reached, delete one first"));
    }
    db.execute("INSERT INTO signatures (user_id, png, created_at) VALUES (?1, ?2, ?3)", params![uid, png, now()])
        .map_err(ise)?;
    Ok((StatusCode::CREATED, Json(json!({"id": db.last_insert_rowid()}))))
}

async fn delete_sig(State(st): State<St>, User(uid): User, Path(id): Path<i64>) -> R<StatusCode> {
    let n = st
        .db
        .lock()
        .unwrap()
        .execute("DELETE FROM signatures WHERE id = ?1 AND user_id = ?2", params![id, uid])
        .map_err(ise)?;
    Ok(if n == 1 { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND })
}

async fn ads_txt(State(st): State<St>) -> R<String> {
    let ads = st.ads.as_ref().ok_or((StatusCode::NOT_FOUND, "not found"))?;
    // f08c47fec0942fa0 is Google's fixed certification authority id for ads.txt.
    Ok(format!("google.com, {}, DIRECT, f08c47fec0942fa0\n", ads.client.trim_start_matches("ca-")))
}

/// AdSense site verification reads the raw HTML, so the loader tag must be in <head>, not added later by JS.
/// data-adsense lets AdSlot.svelte see it is already loaded. `client` is validated by parse_ads.
fn with_ad_script(html: &str, client: &str) -> String {
    let tag = format!(
        "<script async data-adsense src=\"https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client={client}\" crossorigin=\"anonymous\"></script>\n  </head>"
    );
    html.replacen("</head>", &tag, 1)
}

fn open_db(path: &str) -> Connection {
    let db = Connection::open(path).expect("open db");
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, google_sub TEXT NOT NULL UNIQUE, email TEXT NOT NULL, name TEXT, picture TEXT);
         CREATE TABLE IF NOT EXISTS sessions (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, expires_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS signatures (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, png BLOB NOT NULL, created_at INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS signatures_user ON signatures(user_id);",
    )
    .expect("migrate db");
    db
}

fn app(st: St, static_dir: &str) -> Router {
    let csp = HeaderValue::from_str(&csp(st.ads.is_some())).expect("valid csp");
    let h = |name: HeaderName, v: &'static str| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(v));
    let api = Router::new()
        .route("/api/me", get(me))
        .route("/ads.txt", get(ads_txt))
        .route("/api/auth/google", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/signatures", get(list_sigs).post(save_sig))
        .route("/api/signatures/{id}", delete(delete_sig))
        .layer(middleware::from_fn_with_state(st.clone(), rate_limit))
        .layer(h(header::CACHE_CONTROL, "no-store"));
    // Vite puts content hashes in /assets file names, so they never change; everything else must revalidate.
    let assets = Router::new()
        .fallback_service(ServeDir::new(format!("{static_dir}/assets")))
        .layer(h(header::CACHE_CONTROL, "public, max-age=31536000, immutable"));
    let mut root = Router::new().merge(api);
    if let (Some(ads), Ok(html)) = (&st.ads, std::fs::read_to_string(format!("{static_dir}/index.html"))) {
        let page = Html(with_ad_script(&html, &ads.client));
        let index = get(move || async move { page });
        root = root.route("/", index.clone()).route("/index.html", index);
    }
    root
        .nest("/assets", assets)
        .fallback_service(ServeDir::new(static_dir))
        .layer(DefaultBodyLimit::max(512 * 1024))
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, csp))
        .layer(h(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(h(HeaderName::from_static("permissions-policy"), "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=()"))
        .layer(h(header::REFERRER_POLICY, "strict-origin-when-cross-origin"))
        .layer(h(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"))
        .layer(h(HeaderName::from_static("cross-origin-opener-policy"), "same-origin-allow-popups"))
        .layer(h(header::CACHE_CONTROL, "no-cache"))
        .with_state(st)
}

#[tokio::main]
async fn main() {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    // `fillandsign backup <file>`: consistent snapshot of the live database (safe while the server runs).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("backup") {
        let dest = args.get(2).expect("usage: fillandsign backup <file>");
        let _ = std::fs::remove_file(dest); // VACUUM INTO refuses to overwrite
        open_db(&env("DB_PATH", "data.db")).execute("VACUUM INTO ?1", [dest]).expect("backup failed");
        println!("backup written to {dest}");
        return;
    }
    let client_id = std::env::var("GOOGLE_CLIENT_ID").expect("GOOGLE_CLIENT_ID must be set");
    let st = Arc::new(AppState {
        db: Mutex::new(open_db(&env("DB_PATH", "data.db"))),
        client_id,
        ads: parse_ads(std::env::var("ADSENSE_CLIENT").ok(), std::env::var("ADSENSE_SLOT").ok()).expect("adsense config"),
        http: reqwest::Client::builder().timeout(Duration::from_secs(10)).build().unwrap(),
        jwks: RwLock::new(None),
        limiter: Mutex::new(Limiter::default()),
    });
    let addr = env("BIND", "0.0.0.0:8080");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    println!("listening on {addr}");
    axum::serve(listener, app(st, &env("STATIC_DIR", "static"))).await.unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_validation() {
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"rest"].concat();
        assert_eq!(parse_png(&format!("data:image/png;base64,{}", B64.encode(&png))).unwrap(), png);
        assert_eq!(parse_png(&B64.encode(&png)).unwrap(), png);
        assert_eq!(parse_png(&B64.encode(b"<svg onload=alert(1)>")).unwrap_err().0, StatusCode::BAD_REQUEST);
        assert_eq!(parse_png("!!!").unwrap_err().0, StatusCode::BAD_REQUEST);
        assert_eq!(parse_png(&"A".repeat(MAX_PNG_BYTES * 2)).unwrap_err().0, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn ads_config() {
        let s = |v: &str| Some(v.to_string());
        assert!(parse_ads(None, None).unwrap().is_none());
        assert!(parse_ads(s(""), s("")).unwrap().is_none());
        assert_eq!(parse_ads(s("ca-pub-1234567890123456"), s("987")).unwrap().unwrap().slot, "987");
        assert!(parse_ads(s("ca-pub-1234567890123456"), None).is_err());
        assert!(parse_ads(s("pub-1234567890123456"), s("1")).is_err());
        assert!(parse_ads(s("ca-pub-123; script-src *"), s("1")).is_err());
        assert!(parse_ads(s("ca-pub-1234567890123456"), s("12a")).is_err());
        assert!(!csp(false).contains("googlesyndication") && csp(true).contains("googlesyndication"));
        let page = with_ad_script("<html><head><title>x</title></head><body></body></html>", "ca-pub-1234567890123456");
        assert!(page.contains("adsbygoogle.js?client=ca-pub-1234567890123456\" crossorigin=\"anonymous\"></script>\n  </head><body>"));
    }

    #[test]
    fn rate_limiter() {
        let mut l = Limiter::default();
        for _ in 0..WRITES_PER_MINUTE {
            assert!(l.allow("1.1.1.1", 10));
        }
        assert!(!l.allow("1.1.1.1", 10));
        assert!(l.allow("2.2.2.2", 10)); // other clients unaffected
        assert!(l.allow("1.1.1.1", 11)); // new minute resets
    }

    #[test]
    fn backup_snapshot() {
        let dir = std::env::temp_dir().join(format!("fs-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, dest) = (dir.join("a.db"), dir.join("b.db"));
        let db = open_db(src.to_str().unwrap());
        db.execute("INSERT INTO users (google_sub, email) VALUES ('s', 'e')", []).unwrap();
        db.execute("VACUUM INTO ?1", [dest.to_str().unwrap()]).unwrap();
        let n: i64 = Connection::open(&dest).unwrap().query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn rejects_forged_google_token() {
        let st = AppState {
            db: Mutex::new(open_db(":memory:")),
            client_id: "x".into(),
            ads: None,
            http: reqwest::Client::new(),
            jwks: RwLock::new(None),
            limiter: Mutex::new(Limiter::default()),
        };
        assert!(verify_google(&st, "not.a.jwt").await.is_err());
    }
}
