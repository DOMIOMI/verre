//! The signed release feed (`latest.json`) that the built-in updaters read, in the format the
//! release workflow writes for every published version.

use std::{collections::HashMap, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use verre_agent_api::{AgentError, Result};
use verre_proto::rpc::ErrorCode;

use crate::{
    internal,
    updater::{normalize_version, Progress},
};

pub const MANIFEST: &str =
    "https://github.com/EveningStudy/verre/releases/latest/download/latest.json";
const MAX_DOWNLOAD: usize = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    pub_date: Option<String>,
    notes: Option<String>,
    platforms: HashMap<String, Artifact>,
}

#[derive(Deserialize)]
struct Artifact {
    signature: String,
    url: String,
}

/// One platform's download of the newest release.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

/// The newest release for the first of `platforms` the feed lists.
pub async fn latest(manifest: &str, platforms: &[&str]) -> Result<Option<Release>> {
    let mut manifest: Manifest = client()?
        .get(manifest)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(unreachable)?
        .json()
        .await
        .map_err(unreachable)?;
    Ok(platforms
        .iter()
        .find_map(|platform| manifest.platforms.remove(*platform))
        .map(|artifact| Release {
            version: normalize_version(&manifest.version).to_owned(),
            published_at: manifest.pub_date,
            notes: manifest.notes,
            url: artifact.url,
            signature: artifact.signature,
        }))
}

pub async fn download(url: &str, progress: &Progress) -> Result<Vec<u8>> {
    let response = client()?
        .get(url)
        .header("Accept", "application/octet-stream")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(unreachable)?;
    let total = response.content_length();
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(unreachable)?;
        if bytes.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(internal("The update is larger than expected"));
        }
        bytes.extend_from_slice(&chunk);
        progress.received(chunk.len(), total);
    }
    Ok(bytes)
}

/// `pubkey` and `signature` are minisign files in base64, as the Tauri signer writes them. A
/// signature that names a version has to name the announced one, since the feed is not signed.
pub fn verify(pubkey: &str, bytes: &[u8], signature: &str, version: &str) -> Result<()> {
    let text = |encoded: &str| String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok();
    let check = || -> Option<bool> {
        let key = PublicKey::decode(&text(pubkey)?).ok()?;
        let signature = Signature::decode(&text(signature)?).ok()?;
        key.verify(bytes, &signature, true).ok()?;
        Some(
            signature
                .trusted_comment()
                .split('\t')
                .filter_map(|field| field.strip_prefix("version:"))
                .all(|signed| normalize_version(signed) == version),
        )
    };
    match check() {
        Some(true) => Ok(()),
        Some(false) => Err(internal("The update is signed for a different version")),
        None => Err(internal("The update's signature is not valid")),
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("verre/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(internal)
}

fn unreachable(error: reqwest::Error) -> AgentError {
    AgentError::new(
        ErrorCode::AgentUnavailable,
        format!("Could not get the update: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use ring::signature::{Ed25519KeyPair, KeyPair};

    use super::*;

    fn pair(comment: &str, data: &[u8]) -> (String, String) {
        let key = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
        let public = [b"Ed".as_slice(), &[7; 8], key.public_key().as_ref()].concat();
        let public = STANDARD.encode(format!(
            "untrusted comment: public key\n{}\n",
            STANDARD.encode(public)
        ));
        let signature = key.sign(data);
        let global = key.sign(&[signature.as_ref(), comment.as_bytes()].concat());
        let signature = [b"Ed".as_slice(), &[7; 8], signature.as_ref()].concat();
        let signature = STANDARD.encode(format!(
            "untrusted comment: signature\n{}\ntrusted comment: {comment}\n{}\n",
            STANDARD.encode(signature),
            STANDARD.encode(global)
        ));
        (public, signature)
    }

    #[test]
    fn only_a_signed_download_of_the_announced_version_passes() {
        for comment in ["timestamp:1", "timestamp:1\tfile:a.exe\tversion:1.2.0"] {
            let (key, signature) = pair(comment, b"new");
            assert!(verify(&key, b"new", &signature, "1.2.0").is_ok());
            assert!(verify(&key, b"changed", &signature, "1.2.0").is_err());
            assert!(verify("", b"new", &signature, "1.2.0").is_err());
        }
        let (key, older) = pair("timestamp:1\tversion:1.1.0", b"old");
        assert!(verify(&key, b"old", &older, "1.2.0").is_err());
    }

    #[tokio::test]
    async fn takes_the_first_listed_platform() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let manifest = serde_json::json!({
            "version": "v9.0.0",
            "platforms": {
                "windows-x86_64": {"signature": "plain", "url": "http://a"},
                "windows-x86_64-nsis": {"signature": "nsis", "url": "http://b"}
            }
        });
        let app = axum::Router::new().route(
            "/latest.json",
            axum::routing::get(move || async move { axum::Json(manifest) }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
        let url = format!("http://{address}/latest.json");
        let release = latest(&url, &["windows-x86_64-nsis", "windows-x86_64"])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (release.version.as_str(), release.signature.as_str()),
            ("9.0.0", "nsis")
        );
        assert!(latest(&url, &["linux-x86_64"]).await.unwrap().is_none());
    }
}
