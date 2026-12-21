//! WireGuard keys as configs and RouterOS carry them: base64 of 32 bytes. AmneziaWG's header
//! protection key has that form but is shared, not X25519: a [`Secret`].

use crate::Secret;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use curve25519_dalek::scalar::clamp_integer;
use serde::{Deserialize, Serialize};
use std::fmt;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::ZeroizeOnDrop;

#[derive(Debug, PartialEq, Eq)]
pub enum KeyError {
    /// Not base64. The decoder's error is not kept: it names a character of the key and where.
    Base64,
    /// The bytes decoded, not 32.
    Length(usize),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base64 => f.write_str("key is not valid base64"),
            Self::Length(n) => write!(f, "key is {n} bytes, not 32"),
        }
    }
}

impl std::error::Error for KeyError {}

/// Surrounding whitespace is ignored: a key from a file ends in a newline.
pub fn decode_key(b64: &str) -> Result<[u8; 32], KeyError> {
    let bytes = STANDARD.decode(b64.trim()).map_err(|_| KeyError::Base64)?;
    let len = bytes.len();
    bytes.try_into().map_err(|_| KeyError::Length(len))
}

pub fn encode_key(bytes: &[u8; 32]) -> String {
    STANDARD.encode(bytes)
}

/// A key made of `label` repeated to 32 bytes: distinct per label, the same on every run, and
/// plain text once decoded, so it is not mistaken for a real one.
#[cfg(feature = "test-support")]
pub fn fixture_key(label: &str) -> String {
    let mut bytes = [0u8; 32];
    for (b, l) in bytes.iter_mut().zip(label.bytes().cycle()) {
        *b = l;
    }
    encode_key(&bytes)
}

/// Kept as given, so it is written back unchanged; printed and wiped as a [`Secret`], but for the
/// copies decoded from it.
///
/// Equal as X25519 uses it: RouterOS hands back the clamped form of a key generated unclamped.
/// Text that is not a key compares as written.
#[derive(Clone, Serialize, Deserialize, ZeroizeOnDrop)]
#[serde(transparent)]
pub struct PrivateKey(Secret);

impl PrivateKey {
    pub fn generate() -> Self {
        Self(encode_key(&StaticSecret::random().to_bytes()).into())
    }

    pub fn expose(&self) -> &str {
        self.0.expose()
    }

    pub fn public_key(&self) -> Result<String, KeyError> {
        let secret = StaticSecret::from(decode_key(self.expose())?);
        Ok(encode_key(PublicKey::from(&secret).as_bytes()))
    }
}

impl PartialEq for PrivateKey {
    fn eq(&self, other: &Self) -> bool {
        match (clamped(self.expose()), clamped(other.expose())) {
            (Some(a), Some(b)) => a == b,
            _ => self.0 == other.0,
        }
    }
}

impl Eq for PrivateKey {}

fn clamped(b64: &str) -> Option<[u8; 32]> {
    decode_key(b64).ok().map(clamp_integer)
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl From<String> for PrivateKey {
    fn from(b64: String) -> Self {
        Self(b64.into())
    }
}

impl From<&str> for PrivateKey {
    fn from(b64: &str) -> Self {
        Self(b64.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_key(hex: &str) -> [u8; 32] {
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        bytes
    }

    #[test]
    fn decodes_a_key_with_surrounding_whitespace_and_rejects_one_of_the_wrong_length() {
        let bytes = [7; 32];
        for (text, decoded) in [
            (format!(" {}\n", encode_key(&bytes)), Ok(bytes)),
            ("AAAA".to_owned(), Err(KeyError::Length(3))),
        ] {
            assert_eq!(decode_key(&text), decoded, "{text:?}");
        }
    }

    #[test]
    fn a_key_that_is_not_base64_is_refused_without_a_character_of_it() {
        assert_eq!(decode_key("not base64!"), Err(KeyError::Base64));
    }

    /// RFC 7748, section 6.1: Alice's key pair.
    #[test]
    fn derives_the_public_key_of_the_rfc_7748_vector() {
        let private = PrivateKey::from(encode_key(&hex_key(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
        )));
        let public = hex_key("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        assert_eq!(private.public_key(), Ok(encode_key(&public)));
    }

    #[test]
    fn generates_a_key_that_has_a_public_key() {
        let key = PrivateKey::generate();
        decode_key(key.expose()).unwrap();
        decode_key(&key.public_key().unwrap()).unwrap();
    }

    #[test]
    fn debug_output_never_carries_the_key() {
        #[derive(Debug)]
        #[expect(dead_code)]
        struct Interface {
            private_key: PrivateKey,
        }
        let key = PrivateKey::generate();
        let interface = Interface {
            private_key: key.clone(),
        };
        for printed in [
            format!("{key:?}"),
            format!("{interface:?}"),
            format!("{interface:#?}"),
        ] {
            assert!(!printed.contains(key.expose()), "{printed}");
            assert!(printed.contains("<redacted>"), "{printed}");
        }
    }

    /// Every bit set: clamping clears the low three bits of byte 0 and the top bit of byte 31.
    fn all_ones() -> (PrivateKey, PrivateKey) {
        let mut clamped = [0xFF; 32];
        clamped[0] = 0xF8;
        clamped[31] = 0x7F;
        (
            PrivateKey::from(encode_key(&[0xFF; 32])),
            PrivateKey::from(encode_key(&clamped)),
        )
    }

    /// No bit set: clamping sets bit 6 of byte 31.
    fn all_zeros() -> (PrivateKey, PrivateKey) {
        let mut clamped = [0x00; 32];
        clamped[31] = 0x40;
        (
            PrivateKey::from(encode_key(&[0x00; 32])),
            PrivateKey::from(encode_key(&clamped)),
        )
    }

    #[test]
    fn a_key_is_compared_clamped_and_other_text_as_written() {
        let (ones, ones_clamped) = all_ones();
        let (zeros, zeros_clamped) = all_zeros();
        for (generated, clamped) in [(&ones, &ones_clamped), (&zeros, &zeros_clamped)] {
            assert_ne!(
                generated.expose(),
                clamped.expose(),
                "the two differ as text"
            );
        }
        let text = |text: &str| PrivateKey::from(text);
        for (case, left, right, equal) in [
            ("ones, clamped", ones.clone(), ones_clamped.clone(), true),
            ("clamped, ones", ones_clamped, ones.clone(), true),
            ("zeros, clamped", zeros.clone(), zeros_clamped.clone(), true),
            ("clamped, zeros", zeros_clamped, zeros.clone(), true),
            (
                "ones ending in a newline, ones",
                PrivateKey::from(format!("{}\n", ones.expose())),
                ones.clone(),
                true,
            ),
            ("ones, zeros", ones.clone(), zeros, false),
            ("AAAA, AAAA", text("AAAA"), text("AAAA"), true),
            ("AAAA, AAAB", text("AAAA"), text("AAAB"), false),
            ("not base64!, ones", text("not base64!"), ones, false),
        ] {
            assert_eq!(left == right, equal, "{case}");
        }
    }
}
