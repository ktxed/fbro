//! Bounded-memory hashing shared by hash Bros, plus the checksum-sidecar
//! extension table used by both Check hashes discovery and job pairing.
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::Digest;

pub(crate) use crate::ws::protocol::HashAlgorithm;

pub(crate) const HASH_BUFFER_SIZE: usize = 1024 * 1024;

/// Sidecar extensions (compared case-insensitively) and their algorithms.
/// The extension alone decides the algorithm; digests are never guessed.
const SIDECAR_EXTENSIONS: &[(&str, HashAlgorithm)] = &[
    ("b3", HashAlgorithm::Blake3),
    ("blake3", HashAlgorithm::Blake3),
    ("md5", HashAlgorithm::Md5),
    ("md5sum", HashAlgorithm::Md5),
    ("sha1", HashAlgorithm::Sha1),
    ("sha1sum", HashAlgorithm::Sha1),
    ("sha224", HashAlgorithm::Sha224),
    ("sha224sum", HashAlgorithm::Sha224),
    ("sha256", HashAlgorithm::Sha256),
    ("sha256sum", HashAlgorithm::Sha256),
    ("sha384", HashAlgorithm::Sha384),
    ("sha384sum", HashAlgorithm::Sha384),
    ("sha512", HashAlgorithm::Sha512),
    ("sha512sum", HashAlgorithm::Sha512),
];

impl HashAlgorithm {
    /// Every algorithm, in the order Generate hashes offers them.
    pub(crate) const ALL: [HashAlgorithm; 7] = [
        HashAlgorithm::Blake3,
        HashAlgorithm::Sha256,
        HashAlgorithm::Sha512,
        HashAlgorithm::Sha384,
        HashAlgorithm::Sha224,
        HashAlgorithm::Sha1,
        HashAlgorithm::Md5,
    ];

    /// Wire id, identical to the serde name (`"sha256"`).
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Blake3 => "blake3",
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha224 => "sha224",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|algorithm| algorithm.id() == id)
    }

    /// Extension Generate hashes writes (`a.zip` → `a.zip.sha256`).
    pub(crate) fn sidecar_extension(self) -> &'static str {
        match self {
            Self::Blake3 => "b3",
            other => other.id(),
        }
    }

    /// Number of lowercase hexadecimal digits in a digest.
    pub(crate) fn hex_len(self) -> usize {
        match self {
            Self::Blake3 | Self::Sha256 => 64,
            Self::Md5 => 32,
            Self::Sha1 => 40,
            Self::Sha224 => 56,
            Self::Sha384 => 96,
            Self::Sha512 => 128,
        }
    }

    /// User-facing name for progress, result rows, and reports.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Blake3 => "BLAKE3",
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha224 => "SHA-224",
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
        }
    }

    /// Whether a BSD-style record tag (`TAG (name) = digest`) names this
    /// algorithm. Covers coreutils/shasum `--tag` and OpenSSL `dgst` output.
    pub(crate) fn accepts_tag(self, tag: &str) -> bool {
        let tags: &[&str] = match self {
            Self::Blake3 => &["BLAKE3"],
            Self::Md5 => &["MD5"],
            Self::Sha1 => &["SHA1", "SHA-1"],
            Self::Sha224 => &["SHA224", "SHA-224", "SHA2-224"],
            Self::Sha256 => &["SHA256", "SHA-256", "SHA2-256"],
            Self::Sha384 => &["SHA384", "SHA-384", "SHA2-384"],
            Self::Sha512 => &["SHA512", "SHA-512", "SHA2-512"],
        };
        tags.iter().any(|known| known.eq_ignore_ascii_case(tag))
    }
}

/// Map a checksum sidecar name such as `a.zip.SHA256` to its algorithm and
/// counterpart basename (`a.zip`). Returns `None` for unrecognised extensions
/// and for sidecars without a counterpart name (`.b3`).
pub(crate) fn sidecar_algorithm(name: &str) -> Option<(HashAlgorithm, &str)> {
    let (counterpart, extension) = name.rsplit_once('.')?;
    if counterpart.is_empty() {
        return None;
    }
    SIDECAR_EXTENSIONS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(extension))
        .map(|(_, algorithm)| (*algorithm, counterpart))
}

enum Hasher {
    Blake3(Box<blake3::Hasher>),
    Md5(md5::Context),
    Sha1(sha1::Sha1),
    Sha224(sha2::Sha224),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
}

impl Hasher {
    fn new(algorithm: HashAlgorithm) -> Self {
        match algorithm {
            HashAlgorithm::Blake3 => Self::Blake3(Box::new(blake3::Hasher::new())),
            HashAlgorithm::Md5 => Self::Md5(md5::Context::new()),
            HashAlgorithm::Sha1 => Self::Sha1(sha1::Sha1::new()),
            HashAlgorithm::Sha224 => Self::Sha224(sha2::Sha224::new()),
            HashAlgorithm::Sha256 => Self::Sha256(sha2::Sha256::new()),
            HashAlgorithm::Sha384 => Self::Sha384(sha2::Sha384::new()),
            HashAlgorithm::Sha512 => Self::Sha512(sha2::Sha512::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Blake3(hasher) => {
                hasher.update_rayon(data);
            }
            Self::Md5(hasher) => hasher.consume(data),
            Self::Sha1(hasher) => hasher.update(data),
            Self::Sha224(hasher) => hasher.update(data),
            Self::Sha256(hasher) => hasher.update(data),
            Self::Sha384(hasher) => hasher.update(data),
            Self::Sha512(hasher) => hasher.update(data),
        }
    }

    fn finalize_hex(self) -> String {
        match self {
            Self::Blake3(hasher) => hasher.finalize().to_hex().to_string(),
            Self::Md5(hasher) => format!("{:x}", hasher.finalize()),
            Self::Sha1(hasher) => to_hex(&hasher.finalize()),
            Self::Sha224(hasher) => to_hex(&hasher.finalize()),
            Self::Sha256(hasher) => to_hex(&hasher.finalize()),
            Self::Sha384(hasher) => to_hex(&hasher.finalize()),
            Self::Sha512(hasher) => to_hex(&hasher.finalize()),
        }
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Stream `reader` through `algorithm` in bounded buffers, returning the
/// lowercase hexadecimal digest.
pub(crate) fn hash_reader(
    algorithm: HashAlgorithm,
    mut reader: impl Read,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<String, String> {
    let mut hasher = Hasher::new(algorithm);
    let mut buffer = vec![0u8; HASH_BUFFER_SIZE];
    let mut count = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("Cancelled".into());
        }
        let n = match reader.read(&mut buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result.map_err(|e| format!("Cannot read file: {e}"))?,
        };
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        count = count.saturating_add(n as u64);
        progress(count);
    }
    progress(count);
    Ok(hasher.finalize_hex())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [HashAlgorithm; 7] = [
        HashAlgorithm::Blake3,
        HashAlgorithm::Md5,
        HashAlgorithm::Sha1,
        HashAlgorithm::Sha224,
        HashAlgorithm::Sha256,
        HashAlgorithm::Sha384,
        HashAlgorithm::Sha512,
    ];

    fn digest(algorithm: HashAlgorithm, data: &[u8]) -> String {
        hash_reader(algorithm, data, &AtomicBool::new(false), |_| {}).unwrap()
    }

    #[test]
    fn digests_match_known_vectors() {
        let vectors = [
            (HashAlgorithm::Md5, "d41d8cd98f00b204e9800998ecf8427e", "900150983cd24fb0d6963f7d28e17f72"),
            (HashAlgorithm::Sha1, "da39a3ee5e6b4b0d3255bfef95601890afd80709", "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (HashAlgorithm::Sha224, "d14a028c2a3a2bc9476102bb288234c415a2b01f828ea62ac5b3e42f", "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"),
            (HashAlgorithm::Sha256, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            (HashAlgorithm::Sha384, "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b", "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"),
            (HashAlgorithm::Sha512, "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e", "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"),
            (HashAlgorithm::Blake3, "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262", "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"),
        ];
        for (algorithm, empty, abc) in vectors {
            assert_eq!(digest(algorithm, b""), empty, "{algorithm:?} empty");
            assert_eq!(digest(algorithm, b"abc"), abc, "{algorithm:?} abc");
        }
        for algorithm in ALL {
            assert_eq!(digest(algorithm, b"").len(), algorithm.hex_len());
        }
    }

    #[test]
    fn sidecar_extensions_map_case_insensitively_without_guessing() {
        let cases = [
            ("a.b3", HashAlgorithm::Blake3),
            ("a.B3", HashAlgorithm::Blake3),
            ("a.Blake3", HashAlgorithm::Blake3),
            ("a.md5", HashAlgorithm::Md5),
            ("a.MD5SUM", HashAlgorithm::Md5),
            ("a.sha1", HashAlgorithm::Sha1),
            ("a.sha1sum", HashAlgorithm::Sha1),
            ("a.sha224", HashAlgorithm::Sha224),
            ("a.Sha224Sum", HashAlgorithm::Sha224),
            ("archive.zip.sha256", HashAlgorithm::Sha256),
            ("x.SHA256SUM", HashAlgorithm::Sha256),
            ("a.sha384", HashAlgorithm::Sha384),
            ("a.sha384sum", HashAlgorithm::Sha384),
            ("å file .bin.SHA512", HashAlgorithm::Sha512),
            ("a.sha512sum", HashAlgorithm::Sha512),
        ];
        for (name, algorithm) in cases {
            let (found, counterpart) = sidecar_algorithm(name).unwrap();
            assert_eq!(found, algorithm, "{name}");
            assert_eq!(
                format!("{counterpart}.{}", &name[counterpart.len() + 1..]),
                name
            );
        }
        assert_eq!(
            sidecar_algorithm("archive.zip.sha256").unwrap().1,
            "archive.zip"
        );
        for name in [
            "b3",
            ".b3",
            ".SHA256",
            "a.sha",
            "a.hash",
            "a.sha3",
            "a.b2",
            "a.sig",
            "a.b3.txt",
            "SHA256SUMS",
        ] {
            assert!(sidecar_algorithm(name).is_none(), "{name}");
        }
    }

    #[test]
    fn generated_extensions_and_wire_ids_round_trip() {
        assert_eq!(HashAlgorithm::ALL[0], HashAlgorithm::Blake3);
        for algorithm in ALL {
            assert!(HashAlgorithm::ALL.contains(&algorithm));
            assert_eq!(HashAlgorithm::from_id(algorithm.id()), Some(algorithm));
            assert_eq!(
                serde_json::to_value(algorithm).unwrap(),
                serde_json::Value::String(algorithm.id().into())
            );
            let name = format!("a.zip.{}", algorithm.sidecar_extension());
            assert_eq!(sidecar_algorithm(&name), Some((algorithm, "a.zip")));
        }
        assert_eq!(HashAlgorithm::Blake3.sidecar_extension(), "b3");
        assert_eq!(HashAlgorithm::from_id("SHA256"), None);
        assert_eq!(HashAlgorithm::from_id("sha3"), None);
    }

    #[test]
    fn bsd_tags_must_name_the_extension_algorithm() {
        assert!(HashAlgorithm::Sha256.accepts_tag("SHA256"));
        assert!(HashAlgorithm::Sha256.accepts_tag("sha2-256"));
        assert!(HashAlgorithm::Sha1.accepts_tag("SHA1"));
        assert!(HashAlgorithm::Md5.accepts_tag("MD5"));
        assert!(HashAlgorithm::Blake3.accepts_tag("BLAKE3"));
        assert!(!HashAlgorithm::Sha256.accepts_tag("SHA512"));
        assert!(!HashAlgorithm::Sha512.accepts_tag("SHA512-256"));
        assert!(!HashAlgorithm::Md5.accepts_tag("SHA1"));
    }
}
