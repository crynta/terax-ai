//! Phone access crypto: AES-256-GCM, P-256 ECDH and HKDF-SHA256 from ring,
//! the same primitives the phone page uses through WebCrypto (`page/crypto.js`).

use ring::rand::{SecureRandom, SystemRandom};
use ring::{aead, agreement, hkdf};

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub type Key = [u8; KEY_LEN];
pub type Nonce = [u8; NONCE_LEN];

pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    SystemRandom::new().fill(&mut out).ok()?;
    Some(out)
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

fn aead_key(key: &Key) -> aead::LessSafeKey {
    aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, key).expect("AES-256 takes a 32-byte key"),
    )
}

/// Returns `nonce || ciphertext || tag`. The caller guarantees the nonce is
/// never reused with this key.
pub fn seal(key: &Key, nonce: Nonce, aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(NONCE_LEN + plaintext.len() + TAG_LEN);
    body.extend_from_slice(&nonce);
    body.extend_from_slice(plaintext);
    let mut sealed = body.split_off(NONCE_LEN);
    aead_key(key)
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut sealed,
        )
        .expect("AES-GCM sealing cannot fail for in-memory input");
    body.extend_from_slice(&sealed);
    body
}

/// Opens `nonce || ciphertext || tag` and returns the nonce and plaintext.
pub fn open(key: &Key, aad: &[u8], sealed: &[u8]) -> Option<(Nonce, Vec<u8>)> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return None;
    }
    let nonce: Nonce = sealed[..NONCE_LEN].try_into().ok()?;
    let mut body = sealed[NONCE_LEN..].to_vec();
    let plain_len = aead_key(key)
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut body,
        )
        .ok()?
        .len();
    body.truncate(plain_len);
    Some((nonce, body))
}

pub fn derive(ikm: &[u8], salt: &[u8], info: &[u8]) -> Key {
    let mut out = [0u8; KEY_LEN];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt)
        .extract(ikm)
        .expand(&[info], hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF-SHA256 yields 32 bytes");
    out
}

/// Server half of a P-256 exchange with a fresh key: returns our uncompressed
/// public key and the key derived from the shared secret.
pub fn agree(peer_public: &[u8], salt: &[u8], info: &[u8]) -> Option<(Vec<u8>, Key)> {
    let rng = SystemRandom::new();
    let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?;
    let public = private.compute_public_key().ok()?.as_ref().to_vec();
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, peer_public);
    let key =
        agreement::agree_ephemeral(private, &peer, |shared| derive(shared, salt, info)).ok()?;
    Some((public, key))
}

/// Session nonces are a direction tag and a counter, so both sides can seal
/// with one key and no nonce is ever used twice.
pub fn counter_nonce(direction: u8, counter: u64) -> Nonce {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[3] = direction;
    nonce[4..].copy_from_slice(&counter.to_be_bytes());
    nonce
}

pub fn nonce_counter(nonce: &Nonce, direction: u8) -> Option<u64> {
    (nonce[..4] == [0, 0, 0, direction])
        .then(|| u64::from_be_bytes(nonce[4..].try_into().expect("8 bytes")))
}

/// Accepts each counter at most once while tolerating the reordering of
/// requests the page sends concurrently (an RFC 4303 style window).
#[derive(Default)]
pub struct ReplayWindow {
    highest: u64,
    seen: u64,
}

impl ReplayWindow {
    const WIDTH: u64 = 64;

    pub fn accept(&mut self, counter: u64) -> bool {
        if counter == 0 {
            return false;
        }
        if counter > self.highest {
            let shift = counter - self.highest;
            self.seen = if shift >= Self::WIDTH {
                0
            } else {
                self.seen << shift
            };
            self.seen |= 1;
            self.highest = counter;
            return true;
        }
        let offset = self.highest - counter;
        if offset >= Self::WIDTH {
            return false;
        }
        let bit = 1u64 << offset;
        if self.seen & bit != 0 {
            return false;
        }
        self.seen |= bit;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_data_opens_only_with_the_same_key_and_context() {
        let key = [7u8; KEY_LEN];
        let sealed = seal(&key, counter_nonce(1, 9), b"ctx", b"hello");
        assert_eq!(sealed.len(), NONCE_LEN + 5 + TAG_LEN);
        let (nonce, plain) = open(&key, b"ctx", &sealed).expect("opens");
        assert_eq!(plain, b"hello");
        assert_eq!(nonce_counter(&nonce, 1), Some(9));
        assert_eq!(nonce_counter(&nonce, 2), None);
        assert!(open(&[8u8; KEY_LEN], b"ctx", &sealed).is_none());
        assert!(open(&key, b"other", &sealed).is_none());
        let mut tampered = sealed.clone();
        tampered[NONCE_LEN] ^= 1;
        assert!(open(&key, b"ctx", &tampered).is_none());
        assert!(open(&key, b"ctx", &sealed[..NONCE_LEN + TAG_LEN - 1]).is_none());
    }

    #[test]
    fn hkdf_matches_rfc_5869_test_case_1() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0x00..=0x0c).collect();
        let info: Vec<u8> = (0xf0..=0xf9).collect();
        assert_eq!(
            hex(&derive(&ikm, &salt, &info)),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf"
        );
    }

    #[test]
    fn aes_gcm_matches_a_known_vector() {
        // NIST GCM test case 13: 256-bit zero key, zero nonce, empty input.
        let sealed = seal(&[0u8; KEY_LEN], [0u8; NONCE_LEN], b"", b"");
        assert_eq!(
            hex(&sealed[NONCE_LEN..]),
            "530f8afbc74536b9a963b4f1c4cb738b"
        );
    }

    #[test]
    fn both_sides_of_an_exchange_derive_the_same_key() {
        let rng = SystemRandom::new();
        let client = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let client_public = client.compute_public_key().unwrap();
        let (server_public, server_key) = agree(client_public.as_ref(), b"salt", b"info").unwrap();
        assert_eq!(server_public.len(), 65);
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, server_public);
        let client_key =
            agreement::agree_ephemeral(client, &peer, |shared| derive(shared, b"salt", b"info"))
                .unwrap();
        assert_eq!(client_key, server_key);
        assert!(agree(&[4u8; 65], b"salt", b"info").is_none());
    }

    #[test]
    fn replay_window_accepts_each_counter_once_and_tolerates_reordering() {
        let mut window = ReplayWindow::default();
        assert!(!window.accept(0));
        assert!(window.accept(1));
        assert!(window.accept(3));
        assert!(window.accept(2), "late but within the window");
        assert!(!window.accept(2));
        assert!(!window.accept(3));
        assert!(window.accept(100));
        assert!(!window.accept(36), "older than the window");
        assert!(window.accept(37));
        assert!(!window.accept(37));
        assert!(window.accept(1000));
        assert!(!window.accept(100));
    }

    #[test]
    fn hex_is_lowercase() {
        assert_eq!(hex(&[0x00, 0xab, 0x0f]), "00ab0f");
    }
}
