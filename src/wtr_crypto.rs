//! WTR-Lab content decryption.
//!
//! The site's reader encrypts some chapter payloads in the browser with
//! AES-256-GCM.  The serialized form is one of:
//!
//! ```text
//! arr:<iv_b64>:<tag_b64>:<ciphertext_b64>
//! str:<iv_b64>:<tag_b64>:<ciphertext_b64>
//! ```
//!
//! `arr:` decrypts to a JSON array (the chapter body) and `str:` to plain
//! text.  The key is the first 32 bytes of the site's public constant, and the
//! WebCrypto call authenticates `ciphertext || tag`, which is why the tag is
//! appended to the ciphertext before handing it to the Rust crate.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// The first 32 bytes of the constant used by the reader bundle.
const WTR_KEY: &[u8; 32] = b"IJAFUUxjM25hyzL2AZrn0wl7cESED6Ru";

/// Result of decrypting a WTR-Lab payload.
#[derive(Debug, Clone, PartialEq)]
pub enum Decrypted {
    /// `arr:` payloads contain a JSON array of body paragraphs.
    Array(Vec<serde_json::Value>),
    /// `str:` payloads contain plain text.
    Text(String),
}

/// True when `value` looks like an encrypted WTR-Lab payload.
pub fn is_encrypted(value: &str) -> bool {
    value.starts_with("arr:") || value.starts_with("str:")
}

/// Decrypt an `arr:`/`str:` payload.
pub fn decrypt_payload(payload: &str) -> Result<Decrypted> {
    let (kind, rest) = if let Some(rest) = payload.strip_prefix("arr:") {
        ("arr", rest)
    } else if let Some(rest) = payload.strip_prefix("str:") {
        ("str", rest)
    } else {
        return Err(anyhow!("not a WTR-Lab encrypted payload"));
    };

    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() != 3 {
        return Err(anyhow!(
            "invalid WTR-Lab encrypted payload: expected 3 parts, got {}",
            parts.len()
        ));
    }

    let iv = STANDARD
        .decode(parts[0])
        .context("decoding the WTR-Lab content IV")?;
    let tag = STANDARD
        .decode(parts[1])
        .context("decoding the WTR-Lab content tag")?;
    let ciphertext = STANDARD
        .decode(parts[2])
        .context("decoding the WTR-Lab content ciphertext")?;

    if iv.len() != 12 {
        return Err(anyhow!(
            "invalid WTR-Lab content IV length: {} (expected 12)",
            iv.len()
        ));
    }
    if tag.len() != 16 {
        return Err(anyhow!(
            "invalid WTR-Lab content tag length: {} (expected 16)",
            tag.len()
        ));
    }

    // WebCrypto authenticates ciphertext followed by the tag.
    let mut sealed = ciphertext;
    sealed.extend_from_slice(&tag);

    let cipher = Aes256Gcm::new_from_slice(WTR_KEY)
        .map_err(|_| anyhow!("building the WTR-Lab content cipher"))?;
    let nonce = Nonce::from_slice(&iv);
    let plaintext = cipher
        .decrypt(nonce, sealed.as_ref())
        .map_err(|_| anyhow!("WTR-Lab content authentication failed"))?;
    let text = String::from_utf8(plaintext).context("WTR-Lab content is not UTF-8")?;

    if kind == "arr" {
        let values: Vec<serde_json::Value> =
            serde_json::from_str(&text).context("parsing decrypted WTR-Lab body JSON")?;
        Ok(Decrypted::Array(values))
    } else {
        Ok(Decrypted::Text(text))
    }
}

#[cfg(test)]
pub(crate) fn encrypt_for_test(kind: &str, plaintext: &str, iv: [u8; 12]) -> String {
    let cipher = Aes256Gcm::new_from_slice(WTR_KEY).unwrap();
    let sealed = cipher
        .encrypt(Nonce::from_slice(&iv), plaintext.as_bytes())
        .unwrap();
    let split = sealed.len() - 16;
    let (ciphertext, tag) = sealed.split_at(split);
    format!(
        "{kind}:{}:{}:{}",
        STANDARD.encode(iv),
        STANDARD.encode(tag),
        STANDARD.encode(ciphertext)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(kind: &str, plaintext: &str, iv: [u8; 12]) -> String {
        encrypt_for_test(kind, plaintext, iv)
    }

    #[test]
    fn decrypts_array_payloads() {
        let payload = encrypt("arr", r#"["one","two"]"#, [7u8; 12]);
        assert_eq!(
            decrypt_payload(&payload).unwrap(),
            Decrypted::Array(vec![
                serde_json::Value::String("one".into()),
                serde_json::Value::String("two".into()),
            ])
        );
    }

    #[test]
    fn decrypts_string_payloads() {
        let payload = encrypt("str", "line one\nline two", [3u8; 12]);
        assert_eq!(
            decrypt_payload(&payload).unwrap(),
            Decrypted::Text("line one\nline two".into())
        );
    }

    #[test]
    fn rejects_broken_payloads() {
        assert!(decrypt_payload("not encrypted").is_err());
        assert!(decrypt_payload("arr:only:two").is_err());
        assert!(decrypt_payload("arr:AAAA:AAAA:AAAA").is_err());
    }
}
