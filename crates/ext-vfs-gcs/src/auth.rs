//! Service-account authentication: the key file's JSON, the JWT it signs
//! and the bearer token the token endpoint exchanges it for.

use std::time::{Duration, SystemTime};

use base64::Engine as _;
use ext::t;
use serde::Deserialize;
use types::Error;

use crate::ID;

/// The scope every request asks for.
const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";

/// How long a token is asked for, and how long before its end it is
/// renewed.
const LIFETIME: Duration = Duration::from_hours(1);
const MARGIN: Duration = Duration::from_mins(1);

fn message(text: impl Into<String>) -> Error {
    Error::Extension {
        ext: ID,
        source: text.into().into(),
    }
}

/// What is wrong with a JSON, without the text that stood where none
/// belongs: that may be the key or the token itself.
fn wrong(error: &serde_json::Error) -> String {
    let said = error.to_string();
    match said.split_once("string \"") {
        Some((before, _)) => format!("{before}string at column {}", error.column()),
        None => said,
    }
}

/// `path`, where a key file could not be read, as an error may name it. A
/// text that does not look like a path may be the key itself, typed without
/// the JSON around it.
pub(crate) fn path_to_show(path: &str) -> &str {
    let file = std::path::Path::new(path);
    if file.is_absolute() || file.extension().is_some_and(|ext| ext == "json") {
        path
    } else {
        "…"
    }
}

/// What a service account's key file holds, the parts that matter.
#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct ServiceAccount {
    /// The account's e-mail, the JWT's issuer.
    pub client_email: String,
    /// The RSA private key, PEM, PKCS#8.
    pub private_key: String,
    /// Where the JWT is exchanged for a token.
    #[serde(default = "default_token_uri")]
    pub token_uri: String,
}

/// Without the key.
impl std::fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceAccount")
            .field("client_email", &self.client_email)
            .field("token_uri", &self.token_uri)
            .finish_non_exhaustive()
    }
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".to_owned()
}

impl ServiceAccount {
    /// Parses a key file's JSON.
    ///
    /// # Errors
    ///
    /// The plugin's error when the text is not a service account's JSON.
    pub fn parse(json: &str) -> Result<Self, Error> {
        serde_json::from_str(json).map_err(|e| message(t!("gcs-key-not-json", error = wrong(&e))))
    }

    /// The DER of the private key, out of its PEM.
    fn key_der(&self) -> Result<Vec<u8>, Error> {
        let body: String = self
            .private_key
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .map(str::trim)
            .collect();
        base64::engine::general_purpose::STANDARD
            .decode(body)
            .map_err(|e| message(t!("gcs-key-not-pem", error = e.to_string())))
    }

    /// A signed JWT asking for a token valid from `now` for an hour.
    ///
    /// # Errors
    ///
    /// The plugin's error when the key cannot be read or does not sign.
    pub fn jwt(&self, now: SystemTime) -> Result<String, Error> {
        let der = self.key_der()?;
        let key = ring::signature::RsaKeyPair::from_pkcs8(&der)
            .map_err(|e| message(t!("gcs-key-not-rsa", error = e.to_string())))?;
        let iat = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| message(t!("gcs-clock-before-1970")))?
            .as_secs();
        let exp = iat + LIFETIME.as_secs();
        let header = base64url(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "iss": self.client_email,
            "scope": SCOPE,
            "aud": self.token_uri,
            "iat": iat,
            "exp": exp,
        });
        let claims = base64url(claims.to_string().as_bytes());
        let signing_input = format!("{header}.{claims}");
        let mut signature = vec![0u8; key.public().modulus_len()];
        key.sign(
            &ring::signature::RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            signing_input.as_bytes(),
            &mut signature,
        )
        .map_err(|e| message(format!("signing the token request failed: {e}")))?;
        Ok(format!("{signing_input}.{}", base64url(&signature)))
    }
}

fn base64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// A bearer token and when to renew it.
#[derive(Clone)]
pub struct Token {
    /// The token itself.
    pub access_token: String,
    /// When it should be renewed: its end less a margin.
    pub renew_at: SystemTime,
}

/// Without the token itself.
impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("renew_at", &self.renew_at)
            .finish_non_exhaustive()
    }
}

impl Token {
    /// Whether the token is still good to use.
    #[must_use]
    pub fn is_fresh(&self, now: SystemTime) -> bool {
        now < self.renew_at
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// A token's fields out of the token endpoint's answer, valid from `now`.
pub(crate) fn parse_token(json: &str, now: SystemTime) -> Result<Token, Error> {
    let response: TokenResponse = serde_json::from_str(json).map_err(|e| {
        message(format!(
            "the token endpoint answered no token: {}",
            wrong(&e)
        ))
    })?;
    let lifetime = response.expires_in.map_or(LIFETIME, Duration::from_secs);
    Ok(Token {
        access_token: response.access_token,
        renew_at: now + lifetime.saturating_sub(MARGIN),
    })
}

/// Exchanges a service account's JWT for a bearer token.
pub(crate) async fn fetch_token(
    http: &reqwest::Client,
    account: &ServiceAccount,
) -> Result<Token, Error> {
    let now = SystemTime::now();
    // To read an RSA key and to sign with it is arithmetic for a while, and
    // the plugin has one thread for all else.
    let signer = account.clone();
    let jwt = ext::runtime::compute::run(move || signer.jwt(now)).await?;
    let body =
        format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}");
    let response = http
        .post(&account.token_uri)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| message(t!("gcs-token-no-answer", error = e.to_string())))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(message(t!(
            "gcs-token-refused",
            status = status.to_string(),
            answer = text.chars().take(200).collect::<String>()
        )));
    }
    parse_token(&text, now)
}
