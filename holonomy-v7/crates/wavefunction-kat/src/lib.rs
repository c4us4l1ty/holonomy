//! Known-answer-test (KAT) harness for `.wavefunction` primitives.
//!
//! This crate contains **no cryptography**. It defines:
//!
//! 1. a small, dependency-free fixture format for KAT vectors;
//! 2. vector **shape validation** against the sizes fixed by
//!    `holonomy-v7-wavefunction-size` and `PROTECTED-DOCUMENT-DESIGN.md`;
//! 3. an `Implementation` trait that a real crypto backend implements;
//! 4. a runner that compares a backend's output to each vector's expected
//!    values, so KATs execute the moment a backend is wired in.
//!
//! Today the runner validates shape only: there is no backend, so no
//! cryptographic comparison runs. The point is to make the *contract* explicit
//! and enforceable in CI before any crypto code exists, and to catch a
//! fixture/format mismatch (e.g. a vector that is not the draft-11 X-Wing size)
//! as soon as it appears.
//!
//! Fixture format (UTF-8 text). Lines are `key: <hex>` or `key: <integer>`;
//! `#` starts a comment; blank lines are ignored. A fixture is either one
//! `kind: xwing` vector or one `kind: aead` vector.
//!
//! ```text
//! # example (values are illustrative)
//! kind: xwing
//! draft: 11
//! pk: 00..  (1216 bytes)
//! ct: 00..  (1120 bytes)
//! ss: 00..  (32 bytes)
//! sk: 00..  (32 bytes, optional: packed seed for a decapsulation KAT)
//! eseed: 00..  (64 bytes, optional: deterministic encapsulation seed)
//! ```

use holonomy_v7_wavefunction_size as size;
use std::fmt;

/// Feature-gated (`xwing-backend`) draft-11 X-Wing/AEAD reference backend.
/// Test/qualification code only: enabling it pulls PQ dependencies into this
/// crate, so the shipped harness builds without the feature.
#[cfg(feature = "xwing-backend")]
pub mod backend_xwing;

/// A parsed hex/integer field map for one fixture.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Fixture {
    fields: Vec<(String, String)>,
}

/// Errors raised while parsing or validating a fixture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KatError {
    /// A required field is missing.
    MissingField(&'static str),
    /// A field that must be hex is not valid hex.
    InvalidHex(&'static str),
    /// A field that must be an integer is not a valid integer.
    InvalidInteger(&'static str),
    /// A hex field has the wrong length in bytes.
    WrongLength {
        field: &'static str,
        expected: usize,
        actual: usize,
    },
    /// The `kind` field is missing or unknown.
    UnknownKind(String),
    /// A line is not of the `key: value` form.
    MalformedLine(usize),
}

impl fmt::Display for KatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KatError::MissingField(field) => write!(f, "missing field `{field}`"),
            KatError::InvalidHex(field) => write!(f, "field `{field}` is not valid hex"),
            KatError::InvalidInteger(field) => write!(f, "field `{field}` is not a valid integer"),
            KatError::WrongLength {
                field,
                expected,
                actual,
            } => write!(f, "field `{field}` is {actual} bytes, expected {expected}"),
            KatError::UnknownKind(kind) => write!(f, "unknown or missing kind `{kind}`"),
            KatError::MalformedLine(line) => write!(f, "malformed line {line}"),
        }
    }
}

impl std::error::Error for KatError {}

impl Fixture {
    /// Parse a fixture from text.
    pub fn parse(text: &str) -> Result<Self, KatError> {
        let mut fields = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once(':')
                .ok_or(KatError::MalformedLine(index + 1))?;
            fields.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
        Ok(Self { fields })
    }

    fn raw(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Required string field.
    pub fn require(&self, key: &'static str) -> Result<&str, KatError> {
        self.raw(key).ok_or(KatError::MissingField(key))
    }

    /// Required integer field.
    pub fn require_int(&self, key: &'static str) -> Result<u64, KatError> {
        self.require(key)?
            .parse()
            .map_err(|_| KatError::InvalidInteger(key))
    }

    /// Required hex field decoded to bytes.
    pub fn require_hex(&self, key: &'static str) -> Result<Vec<u8>, KatError> {
        decode_hex(self.require(key)?).ok_or(KatError::InvalidHex(key))
    }

    /// The fixture `kind` string.
    pub fn kind(&self) -> String {
        self.raw("kind").unwrap_or("").to_string()
    }
}

pub(crate) fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
        i += 2;
    }
    Some(out)
}

/// Encode bytes as lowercase hex (used in reports and for round-trip tests).
pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The X-Wing packed decapsulation-key length at draft-11: a 32-byte seed
/// (draft §5.1, §5.2). Expansion (`SHAKE256(sk, 96)`) is the backend's job, not
/// the harness's. Note the runbook originally quoted 2464 bytes here; that is
/// the *expanded ML-KEM-768* decapsulation key size, not the packed X-Wing
/// `sk` the draft defines, and draft-11 §5.1 is authoritative.
pub const XWING_SK_LEN: usize = 32;
/// Deterministic encapsulation seed length (draft §5.4.1 `EncapsulateDerand`).
pub const XWING_ESEED_LEN: usize = 64;

/// A validated X-Wing KAT vector.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XWingVector {
    pub draft: u64,
    /// Packed decapsulation key (32-byte seed) when the fixture carries one.
    /// Shape-only placeholder fixtures omit it; real vectors include it, and a
    /// decapsulation KAT is impossible without it (see `run_xwing`).
    pub sk: Option<Vec<u8>>,
    /// Deterministic encapsulation seed (`eseed`, 64 bytes) when the fixture
    /// carries one. Optional, but without it the `EncapsulateDerand` half of
    /// draft §5.4.1 cannot be checked from the fixture alone.
    pub eseed: Option<Vec<u8>>,
    pub pk: Vec<u8>,
    pub ct: Vec<u8>,
    pub ss: Vec<u8>,
}

impl XWingVector {
    /// Parse and shape-validate an X-Wing vector.
    pub fn from_fixture(fixture: &Fixture) -> Result<Self, KatError> {
        let draft = fixture.require_int("draft")?;
        let pk = fixture.require_hex("pk")?;
        let ct = fixture.require_hex("ct")?;
        let ss = fixture.require_hex("ss")?;
        let sk = match fixture.raw("sk") {
            Some(_) => {
                let sk = fixture.require_hex("sk")?;
                check_len("sk", &sk, XWING_SK_LEN)?;
                Some(sk)
            }
            None => None,
        };
        let eseed = match fixture.raw("eseed") {
            Some(_) => {
                let eseed = fixture.require_hex("eseed")?;
                check_len("eseed", &eseed, XWING_ESEED_LEN)?;
                Some(eseed)
            }
            None => None,
        };
        check_len("pk", &pk, size::XWING_CIPHERTEXT_LEN + 96)?; // 1216 = 1120 + 96
        check_len("ct", &ct, size::XWING_CIPHERTEXT_LEN)?;
        check_len("ss", &ss, size::XWING_SHARED_SECRET_LEN)?;
        Ok(Self {
            draft,
            sk,
            eseed,
            pk,
            ct,
            ss,
        })
    }

    /// Whether the vector's draft revision matches the pinned revision.
    pub fn matches_pinned_draft(&self, pinned: u64) -> bool {
        self.draft == pinned
    }
}

/// A validated XChaCha20-Poly1305 AEAD KAT vector.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AeadVector {
    pub key: Vec<u8>,
    pub nonce: Vec<u8>,
    pub aad: Vec<u8>,
    pub plaintext: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl AeadVector {
    /// Parse and shape-validate an AEAD vector.
    pub fn from_fixture(fixture: &Fixture) -> Result<Self, KatError> {
        let key = fixture.require_hex("key")?;
        let nonce = fixture.require_hex("nonce")?;
        let aad = fixture.require_hex("aad")?;
        let plaintext = fixture.require_hex("pt")?;
        let ciphertext = fixture.require_hex("ct")?;
        check_len("key", &key, 32)?;
        check_len("nonce", &nonce, size::AEAD_NONCE_LEN)?;
        // Ciphertext must be plaintext plus exactly one tag.
        check_len("ct", &ciphertext, plaintext.len() + size::AEAD_TAG_LEN)?;
        Ok(Self {
            key,
            nonce,
            aad,
            plaintext,
            ciphertext,
        })
    }
}

fn check_len(field: &'static str, bytes: &[u8], expected: usize) -> Result<(), KatError> {
    if bytes.len() == expected {
        Ok(())
    } else {
        Err(KatError::WrongLength {
            field,
            expected,
            actual: bytes.len(),
        })
    }
}

/// The X-Wing encapsulation key length (public key), per the draft.
pub const XWING_ENCAPSULATION_KEY_LEN: usize = 1216;

/// A crypto backend under test. A real implementation supplies these; the
/// harness never assumes one exists.
pub trait Implementation {
    /// Encapsulate to `pk`, returning `(ciphertext, shared_secret)`.
    fn xwing_encapsulate(&self, pk: &[u8]) -> (Vec<u8>, Vec<u8>);
    /// Decapsulate `ct`, returning the shared secret.
    fn xwing_decapsulate(&self, ct: &[u8]) -> Vec<u8>;
    /// Seal `plaintext` under `key`/`nonce` with `aad` as associated data.
    fn aead_seal(&self, key: &[u8], nonce: &[u8], aad: &[u8], plaintext: &[u8]) -> Vec<u8>;
    /// Open `ciphertext`; `None` on authentication failure.
    fn aead_open(&self, key: &[u8], nonce: &[u8], aad: &[u8], ciphertext: &[u8])
    -> Option<Vec<u8>>;
}

/// Outcome of running one vector against a backend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VectorOutcome {
    /// Shape validated; no backend, so no cryptographic comparison ran.
    ShapeOnly,
    /// Shape validated and the backend reproduced the expected values.
    Match,
    /// Shape validated but the backend disagreed with the expected values.
    Mismatch(&'static str),
}

/// Run every X-Wing vector. With `None`, only shape is checked.
///
/// Contract note (Task C): the trait's `xwing_decapsulate` takes only `ct`, so a
/// backend used here must already hold the matching `sk` — callers construct it
/// per vector from `XWingVector::sk` (preferred option in the runbook). A vector
/// without `sk` run against a backend proves only that the backend reproduces
/// *its own* secret, which is why real fixtures must carry `sk`.
pub fn run_xwing(
    vectors: &[XWingVector],
    backend: Option<&dyn Implementation>,
) -> Vec<VectorOutcome> {
    vectors
        .iter()
        .map(|vector| match backend {
            None => VectorOutcome::ShapeOnly,
            Some(implementation) => {
                let secret = implementation.xwing_decapsulate(&vector.ct);
                if secret == vector.ss {
                    VectorOutcome::Match
                } else {
                    VectorOutcome::Mismatch("xwing decapsulation secret")
                }
            }
        })
        .collect()
}

/// Run every AEAD vector. With `None`, only shape is checked.
pub fn run_aead(
    vectors: &[AeadVector],
    backend: Option<&dyn Implementation>,
) -> Vec<VectorOutcome> {
    vectors
        .iter()
        .map(|vector| match backend {
            None => VectorOutcome::ShapeOnly,
            Some(implementation) => {
                let sealed = implementation.aead_seal(
                    &vector.key,
                    &vector.nonce,
                    &vector.aad,
                    &vector.plaintext,
                );
                if sealed != vector.ciphertext {
                    return VectorOutcome::Mismatch("aead seal");
                }
                match implementation.aead_open(
                    &vector.key,
                    &vector.nonce,
                    &vector.aad,
                    &vector.ciphertext,
                ) {
                    Some(opened) if opened == vector.plaintext => VectorOutcome::Match,
                    _ => VectorOutcome::Mismatch("aead open"),
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_rejects_odd_or_bad() {
        assert_eq!(encode_hex(&[0x00, 0x0f, 0xff]), "000fff");
        assert_eq!(decode_hex("000fff").unwrap(), vec![0x00, 0x0f, 0xff]);
        assert!(decode_hex("0f0").is_none()); // odd length
        assert!(decode_hex("zz").is_none()); // non-hex
    }

    #[test]
    fn fixture_parses_comments_and_blank_lines() {
        let text = "# a comment\nkind: xwing\n\n  draft: 11  # trailing\n";
        let fixture = Fixture::parse(text).unwrap();
        assert_eq!(fixture.kind(), "xwing");
        assert_eq!(fixture.require_int("draft").unwrap(), 11);
    }

    #[test]
    fn malformed_line_is_rejected() {
        let err = Fixture::parse("kind xwing").unwrap_err();
        assert_eq!(err, KatError::MalformedLine(1));
    }

    #[test]
    fn xwing_vector_shape_is_enforced() {
        // Wrong ciphertext length must be rejected before any crypto runs.
        let fixture = Fixture::parse(&format!(
            "kind: xwing\ndraft: 11\npk: {}\nct: {}\nss: {}\n",
            "00".repeat(XWING_ENCAPSULATION_KEY_LEN),
            "00".repeat(10), // wrong: should be 1120
            "00".repeat(32),
        ))
        .unwrap();
        let err = XWingVector::from_fixture(&fixture).unwrap_err();
        assert_eq!(
            err,
            KatError::WrongLength {
                field: "ct",
                expected: size::XWING_CIPHERTEXT_LEN,
                actual: 10,
            }
        );
    }

    #[test]
    fn correct_length_xwing_vector_validates() {
        let fixture = Fixture::parse(&format!(
            "kind: xwing\ndraft: 11\npk: {}\nct: {}\nss: {}\n",
            "00".repeat(XWING_ENCAPSULATION_KEY_LEN),
            "00".repeat(size::XWING_CIPHERTEXT_LEN),
            "00".repeat(size::XWING_SHARED_SECRET_LEN),
        ))
        .unwrap();
        let vector = XWingVector::from_fixture(&fixture).unwrap();
        assert!(vector.matches_pinned_draft(11));
        assert!(!vector.matches_pinned_draft(6));
    }

    #[test]
    fn aead_vector_requires_plaintext_plus_tag() {
        let base = |ct_len: usize| {
            Fixture::parse(&format!(
                "kind: aead\nkey: {}\nnonce: {}\naad: {}\npt: {}\nct: {}\n",
                "11".repeat(32),
                "22".repeat(size::AEAD_NONCE_LEN),
                "33".repeat(4),
                "44".repeat(100),
                "55".repeat(ct_len),
            ))
            .unwrap()
        };
        // 100 plaintext + 16 tag = 116.
        assert!(AeadVector::from_fixture(&base(116)).is_ok());
        assert_eq!(
            AeadVector::from_fixture(&base(100)).unwrap_err(),
            KatError::WrongLength {
                field: "ct",
                expected: 116,
                actual: 100,
            }
        );
    }

    /// The shipped fixtures must parse and shape-validate, or CI's fixture
    /// directory check would fail. This keeps them honest as the format evolves.
    #[test]
    fn shipped_sample_fixtures_validate() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().map(|e| e == "kat").unwrap_or(false) {
                let text = std::fs::read_to_string(&path).unwrap();
                let fixture = Fixture::parse(&text).unwrap();
                match fixture.kind().as_str() {
                    "xwing" => {
                        XWingVector::from_fixture(&fixture).unwrap();
                        seen += 1;
                    }
                    "aead" => {
                        AeadVector::from_fixture(&fixture).unwrap();
                        seen += 1;
                    }
                    other => panic!("fixture {} has unknown kind {other}", path.display()),
                }
            }
        }
        assert!(seen >= 2, "expected the shipped xwing and aead fixtures");
    }

    /// A real vector is self-contained: `sk` and `eseed` are both present and
    /// shape-checked even with no backend compiled in, so CI's shape-only run
    /// still catches a truncated `eseed` (which would silently disable the
    /// `EncapsulateDerand` half of the KAT).
    #[test]
    fn real_vectors_carry_sk_and_eseed_at_the_draft_lengths() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
        let mut real = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.starts_with("xwing-draft-11-") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let vector = XWingVector::from_fixture(&Fixture::parse(&text).unwrap()).unwrap();
            assert_eq!(
                vector.sk.as_deref().map(<[u8]>::len),
                Some(XWING_SK_LEN),
                "{name}: packed sk must be the draft's {XWING_SK_LEN}-byte seed"
            );
            assert_eq!(
                vector.eseed.as_deref().map(<[u8]>::len),
                Some(XWING_ESEED_LEN),
                "{name}: eseed must be {XWING_ESEED_LEN} bytes"
            );
            real += 1;
        }
        assert_eq!(real, 3, "expected the three real Appendix C vectors");
    }

    #[test]
    fn an_eseed_of_the_wrong_length_is_rejected() {
        let fixture = Fixture::parse(&format!(
            "kind: xwing\ndraft: 11\npk: {}\nct: {}\nss: {}\neseed: {}\n",
            "00".repeat(XWING_ENCAPSULATION_KEY_LEN),
            "00".repeat(size::XWING_CIPHERTEXT_LEN),
            "00".repeat(size::XWING_SHARED_SECRET_LEN),
            "00".repeat(XWING_ESEED_LEN - 1),
        ))
        .unwrap();
        assert_eq!(
            XWingVector::from_fixture(&fixture).unwrap_err(),
            KatError::WrongLength {
                field: "eseed",
                expected: XWING_ESEED_LEN,
                actual: XWING_ESEED_LEN - 1,
            }
        );
    }

    #[test]
    fn shape_only_when_no_backend() {
        let fixture = Fixture::parse(&format!(
            "kind: xwing\ndraft: 11\npk: {}\nct: {}\nss: {}\n",
            "00".repeat(XWING_ENCAPSULATION_KEY_LEN),
            "00".repeat(size::XWING_CIPHERTEXT_LEN),
            "00".repeat(size::XWING_SHARED_SECRET_LEN),
        ))
        .unwrap();
        let vector = XWingVector::from_fixture(&fixture).unwrap();
        let outcomes = run_xwing(&[vector], None);
        assert_eq!(outcomes, vec![VectorOutcome::ShapeOnly]);
    }

    /// A deliberately fake backend that echoes expected values, to prove the
    /// runner's match/mismatch plumbing works without real cryptography.
    struct EchoBackend {
        secret: Vec<u8>,
    }

    impl Implementation for EchoBackend {
        fn xwing_encapsulate(&self, _pk: &[u8]) -> (Vec<u8>, Vec<u8>) {
            (Vec::new(), self.secret.clone())
        }
        fn xwing_decapsulate(&self, _ct: &[u8]) -> Vec<u8> {
            self.secret.clone()
        }
        fn aead_seal(&self, _k: &[u8], _n: &[u8], _a: &[u8], pt: &[u8]) -> Vec<u8> {
            pt.to_vec()
        }
        fn aead_open(&self, _k: &[u8], _n: &[u8], _a: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
            Some(ct.to_vec())
        }
    }

    #[test]
    fn runner_reports_match_and_mismatch() {
        let good = XWingVector {
            draft: 11,
            sk: None,
            eseed: None,
            pk: vec![0; XWING_ENCAPSULATION_KEY_LEN],
            ct: vec![0; size::XWING_CIPHERTEXT_LEN],
            ss: vec![7; 32],
        };
        let backend = EchoBackend {
            secret: vec![7; 32],
        };
        assert_eq!(
            run_xwing(std::slice::from_ref(&good), Some(&backend)),
            vec![VectorOutcome::Match]
        );
        let wrong = EchoBackend {
            secret: vec![9; 32],
        };
        assert_eq!(
            run_xwing(std::slice::from_ref(&good), Some(&wrong)),
            vec![VectorOutcome::Mismatch("xwing decapsulation secret")]
        );
    }
}
