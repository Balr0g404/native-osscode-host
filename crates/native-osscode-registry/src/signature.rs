//! Signatures of extensions, as Open VSX makes them: an Ed25519 signature of
//! the whole VSIX, in a zip (`.signature.sig`), and a public key in PEM.

use std::fmt;
use std::io::{Cursor, Read};

use ed25519_compact::{PublicKey, Signature, VerifyingState};
use zip::ZipArchive;

use crate::install::InstallError;
use crate::model::Release;
use crate::openvsx::OpenVsx;

/// It also lists the files of the extension, with their digests.
const MAX_SIGNATURE_ARCHIVE: u64 = 16 * 1024 * 1024;
const MAX_KEY: u64 = 4096;
const ENTRY: &str = ".signature.sig";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureError {
    /// The download is not what was signed.
    Mismatch,
    /// The signature or its key is not what Open VSX publishes.
    Unreadable(&'static str),
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignatureError::Mismatch => {
                f.write_str("the download does not match the signature the registry publishes")
            }
            SignatureError::Unreadable(what) => {
                write!(f, "the signature cannot be checked: {what}")
            }
        }
    }
}

impl std::error::Error for SignatureError {}

/// Checks a signature as the file goes by.
pub(crate) struct Verifier {
    key: PublicKey,
    state: VerifyingState,
}

impl Verifier {
    fn new(archive: &[u8], key: &[u8]) -> Result<Self, SignatureError> {
        let unreadable = SignatureError::Unreadable;
        let key = std::str::from_utf8(key)
            .ok()
            .and_then(|pem| PublicKey::from_pem(pem.trim()).ok())
            .ok_or(unreadable("its key is not an Ed25519 key"))?;
        let mut archive = ZipArchive::new(Cursor::new(archive))
            .map_err(|_| unreadable("it is not an archive"))?;
        let entry = archive
            .by_name(ENTRY)
            .map_err(|_| unreadable("the archive has no signature"))?;
        let mut bytes = Vec::new();
        entry
            .take(Signature::BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| unreadable("the archive is damaged"))?;
        let signature = Signature::from_slice(&bytes)
            .map_err(|_| unreadable("it is not an Ed25519 signature"))?;
        let state = key
            .verify_incremental(&signature)
            .map_err(|_| SignatureError::Mismatch)?;
        Ok(Self { key, state })
    }

    pub(crate) fn key(&self) -> &[u8] {
        &self.key[..]
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.state.absorb(bytes);
    }

    pub(crate) fn finish(self) -> Result<(), SignatureError> {
        self.state.verify().map_err(|_| SignatureError::Mismatch)
    }
}

/// What checks the download of `release`; `None` when the registry publishes
/// no signature for it, or not with which key. One that cannot be read is an
/// error: it is not the same as having none.
pub(crate) fn published(
    registry: &OpenVsx,
    release: &Release,
) -> Result<Option<Verifier>, InstallError> {
    let (Some(signature), Some(key)) = (&release.signature_url, &release.public_key_url) else {
        return Ok(None);
    };
    let archive = registry.fetch_checked(signature, MAX_SIGNATURE_ARCHIVE, Vec::new())?;
    let key = registry.fetch_checked(key, MAX_KEY, Vec::new())?;
    Verifier::new(&archive, &key)
        .map(Some)
        .map_err(InstallError::Signature)
}
