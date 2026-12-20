//! Bounded, single-entry MSAPP packages. The filesystem and the offline
//! distributor share this decoder and one build-time publisher trust anchor.
#![no_std]

use core::str;
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

pub const PUBLISHER: [u8; 32] = *include_bytes!("../../../assets/msapp/publisher.pub");
pub const MAX_SOURCE: usize = 16 * 1024;
pub const MAX_BYTES: usize = MAX_SOURCE + 512;
pub const SDK: u32 = 1;
pub const READ: u32 = 1;
pub const WRITE: u32 = 2;
const MAGIC: &[u8; 8] = b"MSAPP01\0";
const ENTRY: &[u8] = b"\0mica\0app/main.mica\0";
const QUOTA: u32 = 4096;
const HEADER: &str = "--!mica 1\n--!allow gui.window\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidFormat,
    UntrustedPublisher,
    InvalidSignature,
    Unsupported,
    InvalidDigest,
    InvalidSource,
    InvalidPermissions,
}

#[derive(Debug)]
pub struct Package<'a> {
    pub slot: u32,
    pub id: &'static str,
    pub publisher: [u8; 32],
    pub version: u32,
    pub data_version: u32,
    pub rights: u32,
    pub quota: u32,
    /// SHA-256 of the entry bytes. The signature covers the whole manifest and entry.
    pub digest: [u8; 32],
    pub source: &'a str,
}

pub fn app_id(slot: u32) -> Option<&'static str> {
    match slot {
        1 => Some("org.microsystem.capture"),
        2 => Some("org.microsystem.review"),
        _ => None,
    }
}

fn rights(version: u32) -> Result<u32, Error> {
    match version {
        1 => Ok(READ),
        2 => Ok(READ | WRITE),
        _ => Err(Error::Unsupported),
    }
}

fn validate_source(source: &str) -> Result<(), Error> {
    if source.len() > MAX_SOURCE || source.contains('\0') {
        return Err(Error::InvalidSource);
    }
    let body = source
        .strip_prefix(HEADER)
        .ok_or(Error::InvalidPermissions)?;
    if body
        .lines()
        .any(|line| line.trim_start().starts_with("--!"))
    {
        return Err(Error::InvalidPermissions);
    }
    if body.trim().is_empty() {
        return Err(Error::InvalidSource);
    }
    Ok(())
}

/// Reject other publishers, unsigned bytes, unsupported capabilities and
/// ambiguous encodings before returning any executable source.
pub fn verify(bytes: &[u8]) -> Result<Package<'_>, Error> {
    verify_for(bytes, PUBLISHER)
}

fn verify_for(bytes: &[u8], publisher: [u8; 32]) -> Result<Package<'_>, Error> {
    if !(104 + 64..=MAX_BYTES).contains(&bytes.len()) || !bytes.starts_with(MAGIC) {
        return Err(Error::InvalidFormat);
    }
    let (body, signature) = bytes.split_at(bytes.len() - 64);
    if body[8..40] != publisher {
        return Err(Error::UntrustedPublisher);
    }
    let key = VerifyingKey::from_bytes(&publisher).map_err(|_| Error::UntrustedPublisher)?;
    let sig = Signature::from_slice(signature).map_err(|_| Error::InvalidFormat)?;
    key.verify_strict(body, &sig)
        .map_err(|_| Error::InvalidSignature)?;

    // Eight fixed-width little-endian fields precede the single resource hash.
    let word = |i: usize| u32::from_le_bytes(body[i..i + 4].try_into().unwrap());
    let slot = word(40);
    let id = app_id(slot).ok_or(Error::Unsupported)?;
    let version = word(44);
    let data_version = word(48);
    let quota = word(56);
    if data_version != version || word(60) != SDK {
        return Err(Error::Unsupported);
    }
    if word(52) != rights(version)? || quota != QUOTA || word(64) != 0 {
        return Err(Error::InvalidPermissions);
    }
    let raw = body[104..]
        .strip_prefix(id.as_bytes())
        .and_then(|tail| tail.strip_prefix(ENTRY))
        .ok_or(Error::InvalidFormat)?;
    if raw.len() != word(68) as usize || raw.len() > MAX_SOURCE {
        return Err(Error::InvalidFormat);
    }
    let digest: [u8; 32] = Sha256::digest(raw).into();
    if body[72..104] != digest {
        return Err(Error::InvalidDigest);
    }
    let source = str::from_utf8(raw).map_err(|_| Error::InvalidSource)?;
    validate_source(source)?;
    Ok(Package {
        slot,
        id,
        publisher,
        version,
        data_version,
        rights: word(52),
        quota,
        digest,
        source,
    })
}

#[cfg(any(feature = "signing", test))]
extern crate alloc;

/// Host-only encoder. Produce a deterministic signature over the exact wire image.
#[cfg(any(feature = "signing", test))]
pub fn sign(
    seed: &[u8; 32],
    slot: u32,
    version: u32,
    source: &str,
) -> Result<alloc::vec::Vec<u8>, Error> {
    use ed25519_dalek::{Signer, SigningKey};
    let id = app_id(slot).ok_or(Error::Unsupported)?;
    validate_source(source)?;
    let key = SigningKey::from_bytes(seed);
    let mut bytes = alloc::vec::Vec::with_capacity(256 + source.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(key.verifying_key().as_bytes());
    for value in [
        slot,
        version,
        version,
        rights(version)?,
        QUOTA,
        SDK,
        0,
        source.len() as u32,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&Sha256::digest(source.as_bytes()));
    bytes.extend_from_slice(id.as_bytes());
    bytes.extend_from_slice(ENTRY);
    bytes.extend_from_slice(source.as_bytes());
    let signature = key.sign(&bytes);
    bytes.extend_from_slice(&signature.to_bytes());
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use ed25519_dalek::{Signer, SigningKey};

    const SAMPLE: &[u8] = include_bytes!("../../../assets/msapp/tests/1-1.msapp");
    const ENTRY_SOURCE: &str = include_str!("../../../assets/mica/mobile-capture-v1.mica");

    #[test]
    fn distributed_entry_is_authenticated_and_bound_to_the_catalog() {
        let app = verify(SAMPLE).unwrap();
        assert_eq!((app.slot, app.version, app.rights), (1, 1, READ));
        assert_eq!(app.source, ENTRY_SOURCE);
        let failure = include_bytes!("../../../assets/msapp/tests/faults/trial-failure.msapp");
        assert_eq!(
            verify(failure).unwrap().source,
            include_str!("../../../assets/msapp/tests/faults/trial-failure.mica")
        );
        let tampered = include_bytes!("../../../assets/msapp/tests/faults/tampered.msapp");
        assert_eq!(verify(tampered).unwrap_err(), Error::InvalidSignature);
    }

    #[test]
    fn reject_wrong_publisher_unsigned_changes_and_incomplete_packages() {
        let foreign = sign(&[8; 32], 1, 1, ENTRY_SOURCE).unwrap();
        assert_eq!(verify(&foreign).unwrap_err(), Error::UntrustedPublisher);
        for index in [
            40,
            44,
            48,
            52,
            56,
            60,
            64,
            72,
            104,
            SAMPLE.len() - 65,
            SAMPLE.len() - 1,
        ] {
            let mut changed = SAMPLE.to_vec();
            changed[index] ^= 1;
            assert_eq!(verify(&changed).unwrap_err(), Error::InvalidSignature);
        }
        for length in [0, 7, 39, 103, 167, 168, SAMPLE.len() - 1] {
            assert!(verify(&SAMPLE[..length]).is_err());
        }
        let mut extended = SAMPLE.to_vec();
        extended.push(0);
        assert!(verify(&extended).is_err());
    }

    #[test]
    fn even_signed_packages_must_obey_runtime_and_device_policy() {
        let key = SigningKey::from_bytes(&[9; 32]);
        let trusted = key.verifying_key().to_bytes();
        let baseline = sign(&key.to_bytes(), 2, 2, ENTRY_SOURCE).unwrap();
        let decoded = verify_for(&baseline, trusted).unwrap();
        assert_eq!((decoded.data_version, decoded.rights), (2, READ | WRITE));
        for (index, err) in [
            (40, Error::Unsupported),
            (44, Error::Unsupported),
            (48, Error::Unsupported),
            (52, Error::InvalidPermissions),
            (56, Error::InvalidPermissions),
            (60, Error::Unsupported),
            (64, Error::InvalidPermissions),
            (68, Error::InvalidFormat),
            (72, Error::InvalidDigest),
            (104, Error::InvalidFormat),
        ] {
            let mut body = baseline[..baseline.len() - 64].to_vec();
            body[index] = 99;
            let sig = key.sign(&body);
            body.extend_from_slice(&sig.to_bytes());
            assert_eq!(verify_for(&body, trusted).unwrap_err(), err);
        }
    }

    #[test]
    fn sign_only_bounded_gui_entries() {
        let secret = [7; 32];
        let injected = format!("{HEADER}  --!allow fs.read:/data\nprint(0)\n");
        assert_eq!(
            sign(&secret, 1, 1, &injected),
            Err(Error::InvalidPermissions)
        );
        let mut full = format!("{HEADER}{}", "x".repeat(MAX_SOURCE - HEADER.len()));
        let package = sign(&secret, 1, 1, &full).unwrap();
        let key = SigningKey::from_bytes(&secret).verifying_key();
        assert_eq!(verify_for(&package, key.to_bytes()).unwrap().source, full);
        full.push('x');
        assert_eq!(sign(&secret, 1, 1, &full), Err(Error::InvalidSource));
    }
}
