//! What nobody but the people of a folio can read. The server between them has only this.

use std::fmt::Display;

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};

/// The key of one room, for one generation. The home of a person makes it from that of the folder.
pub(crate) type Key = [u8; 32];

const NONCE: usize = 24;

/// What sealed bytes are held to. Bytes of another place, another person or another room do not
/// open.
#[derive(Clone, Copy)]
pub(crate) struct Held<'a> {
    pub kind: &'a str,
    pub room: &'a str,
    pub generation: u64,
    pub site: u32,
    pub number: u64,
    pub base: u64,
}

impl Held<'_> {
    fn bytes(&self) -> Vec<u8> {
        let Self {
            kind,
            room,
            generation,
            site,
            number,
            base,
        } = self;
        let parts: [&dyn Display; 7] = [
            &"synck-sealed-room-v1",
            kind,
            room,
            generation,
            site,
            number,
            base,
        ];
        parts.map(|part| part.to_string()).join("|").into_bytes()
    }
}

pub(crate) fn seal(key: &Key, held: &Held, bytes: &[u8]) -> Vec<u8> {
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).expect("the system gives random numbers");
    let aad = held.bytes();
    let payload = Payload {
        msg: bytes,
        aad: &aad,
    };
    let sealed = XChaCha20Poly1305::new(key.into()).encrypt(&XNonce::from(nonce), payload);
    let mut out = nonce.to_vec();
    out.extend(sealed.expect("it fits in memory"));
    out
}

pub(crate) fn open(key: &Key, held: &Held, sealed: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
    let aad = held.bytes();
    let payload = Payload {
        msg: sealed,
        aad: &aad,
    };
    let key = XChaCha20Poly1305::new(key.into());
    key.decrypt(&XNonce::from(*nonce), payload).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_bytes_open_only_where_they_belong() {
        let held = Held {
            kind: "change",
            room: "r",
            generation: 2,
            site: 3,
            number: 4,
            base: 5,
        };
        assert_eq!(held.bytes(), b"synck-sealed-room-v1|change|r|2|3|4|5");
        let key = [7; 32];
        let sealed = seal(&key, &held, b"words");
        assert_eq!(open(&key, &held, &sealed).unwrap(), b"words");
        assert_ne!(seal(&key, &held, b"words"), sealed);
        assert!(open(&[8; 32], &held, &sealed).is_none());
        assert!(open(&key, &Held { site: 4, ..held }, &sealed).is_none());
        assert!(open(&key, &Held { base: 6, ..held }, &sealed).is_none());
        let mut other = sealed.clone();
        *other.last_mut().unwrap() ^= 1;
        assert!(open(&key, &held, &other).is_none());
        assert!(open(&key, &held, b"short").is_none());
    }
}
