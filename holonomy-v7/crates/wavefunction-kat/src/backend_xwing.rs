//! Feature-gated (`xwing-backend`) reference backend for Task C: X-Wing at
//! pinned draft-11 (§5 of `draft-connolly-cfrg-xwing-kem-11`) plus
//! XChaCha20-Poly1305, implementing [`Implementation`] for the KAT runner.
//!
//! This module is **test/qualification code only**. It is compiled solely when
//! the `xwing-backend` feature is enabled, so the shipped harness binary links
//! no PQ dependency. The combiner is written here directly from the draft
//! text — no crate's X-Wing type is used:
//!
//! ```text
//! ss = SHA3-256(ss_M ‖ ss_X ‖ ct_X ‖ pk_X ‖ label)   label = 5c2e2f2f5e5c
//! expandDecapsulationKey(sk): SHAKE256(sk, 96) →
//!   ML-KEM-768.KeyGen_internal(expanded[0:32], expanded[32:64]), sk_X = expanded[64:96]
//! ```
//!
//! Backends: RustCrypto `ml-kem` 0.3.4 for ML-KEM-768 (its docs track
//! FIPS 203; the exact revision statement is recorded in
//! `LOCAL-QUALIFICATION.md` §C), `x25519-dalek` 2.0.1 for X25519, `sha3` 0.12
//! for SHA3-256/SHAKE256.

use sha3::{
    Sha3_256, Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};

use crate::Implementation;

/// Draft-11 `XWingLabel` (`\./` + `/^\`), draft §5.3.
const XWING_LABEL: [u8; 6] = [0x5c, 0x2e, 0x2f, 0x2f, 0x5e, 0x5c];

const MLKEM768_PK_LEN: usize = 1184;
const MLKEM768_CT_LEN: usize = 1088;

fn combiner(ss_m: &[u8], ss_x: &[u8], ct_x: &[u8], pk_x: &[u8]) -> [u8; 32] {
    use sha3::Digest as _;
    let mut input = Vec::with_capacity(ss_m.len() + ss_x.len() + ct_x.len() + pk_x.len() + 6);
    input.extend_from_slice(ss_m);
    input.extend_from_slice(ss_x);
    input.extend_from_slice(ct_x);
    input.extend_from_slice(pk_x);
    input.extend_from_slice(&XWING_LABEL);
    Sha3_256::digest(&input).into()
}

fn x25519(sk: &[u8; 32], pk: &[u8; 32]) -> [u8; 32] {
    let secret = x25519_dalek::StaticSecret::from(*sk);
    let public = x25519_dalek::PublicKey::from(*pk);
    *secret.diffie_hellman(&public).as_bytes()
}

fn x25519_base(sk: &[u8; 32]) -> [u8; 32] {
    let secret = x25519_dalek::StaticSecret::from(*sk);
    *x25519_dalek::PublicKey::from(&secret).as_bytes()
}

/// An X-Wing backend holding one expanded decapsulation key (draft §5.2),
/// constructed per vector from the fixture's 32-byte packed `sk` seed.
pub struct XWingBackend {
    dk_m: ml_kem::ml_kem_768::DecapsulationKey,
    sk_x: [u8; 32],
    pk_x: [u8; 32],
    pk_m: Vec<u8>,
}

impl XWingBackend {
    /// Expand a 32-byte packed `sk` seed per draft §5.2
    /// (`expandDecapsulationKey`).
    #[must_use]
    pub fn from_sk(sk_seed: &[u8; 32]) -> Self {
        let mut hasher = Shake256::default();
        hasher.update(sk_seed);
        let mut expanded = [0u8; 96];
        hasher.finalize_xof().read(&mut expanded);

        let mut mlkem_seed = ml_kem::Seed::default();
        mlkem_seed.copy_from_slice(&expanded[0..64]);
        let dk_m = ml_kem::ml_kem_768::DecapsulationKey::from_seed(mlkem_seed);
        let pk_m = {
            use ml_kem::kem::KeyExport as _;
            dk_m.encapsulation_key().to_bytes().to_vec()
        };
        let mut sk_x = [0u8; 32];
        sk_x.copy_from_slice(&expanded[64..96]);
        Self {
            dk_m,
            sk_x,
            pk_x: x25519_base(&sk_x),
            pk_m,
        }
    }

    /// The 1216-byte encapsulation key this backend's `sk` expands to
    /// (`pk_M ‖ pk_X`, draft §5.2) — for asserting key-derivation agreement
    /// with a vector's `pk` before trusting any decapsulation result.
    #[must_use]
    pub fn encapsulation_key(&self) -> Vec<u8> {
        let mut pk = self.pk_m.clone();
        pk.extend_from_slice(&self.pk_x);
        pk
    }

    /// Deterministic encapsulation (draft §5.4.1 `EncapsulateDerand`) for a
    /// 64-byte `eseed`: ML-KEM randomness `eseed[0:32]`, X25519 ephemeral
    /// `eseed[32:64]`. Returns `(ct, ss)`.
    #[must_use]
    pub fn encapsulate_derand(pk: &[u8], eseed: &[u8; 64]) -> (Vec<u8>, [u8; 32]) {
        assert_eq!(pk.len(), MLKEM768_PK_LEN + 32);
        let mut pk_m_bytes = ml_kem::Key::<ml_kem::ml_kem_768::EncapsulationKey>::default();
        pk_m_bytes.copy_from_slice(&pk[..MLKEM768_PK_LEN]);
        let ek_m = ml_kem::ml_kem_768::EncapsulationKey::new(&pk_m_bytes)
            .expect("vector pk_M must be a valid ML-KEM-768 encapsulation key");
        let mut m = ml_kem::B32::default();
        m.copy_from_slice(&eseed[0..32]);
        let (ct_m, ss_m) = ek_m.encapsulate_deterministic(&m);

        let mut ek_x = [0u8; 32];
        ek_x.copy_from_slice(&eseed[32..64]);
        let mut pk_x = [0u8; 32];
        pk_x.copy_from_slice(&pk[MLKEM768_PK_LEN..]);
        let ct_x = x25519_base(&ek_x);
        let ss_x = x25519(&ek_x, &pk_x);

        let ss = combiner(&ss_m, &ss_x, &ct_x, &pk_x);
        let mut ct = ct_m.to_vec();
        ct.extend_from_slice(&ct_x);
        (ct, ss)
    }
}

impl Implementation for XWingBackend {
    fn xwing_encapsulate(&self, pk: &[u8]) -> (Vec<u8>, Vec<u8>) {
        // Randomized encapsulation as EncapsulateDerand over fresh OS entropy
        // (draft §5.4.1 note: Encapsulate is EncapsulateDerand(pk, random(64))).
        let mut eseed = [0u8; 64];
        getrandom::getrandom(&mut eseed).expect("OS CSPRNG must be available");
        let (ct, ss) = Self::encapsulate_derand(pk, &eseed);
        (ct, ss.to_vec())
    }

    fn xwing_decapsulate(&self, ct: &[u8]) -> Vec<u8> {
        assert_eq!(ct.len(), MLKEM768_CT_LEN + 32);
        let ss_m = ml_kem::kem::Decapsulate::decapsulate_slice(&self.dk_m, &ct[..MLKEM768_CT_LEN])
            .expect("1088-byte ML-KEM ciphertext");
        let mut ct_x = [0u8; 32];
        ct_x.copy_from_slice(&ct[MLKEM768_CT_LEN..]);
        let ss_x = x25519(&self.sk_x, &ct_x);
        combiner(&ss_m, &ss_x, &ct_x, &self.pk_x).to_vec()
    }

    fn aead_seal(&self, key: &[u8], nonce: &[u8], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
        use chacha20poly1305::aead::{Aead, KeyInit, Payload};
        let cipher =
            chacha20poly1305::XChaCha20Poly1305::new_from_slice(key).expect("32-byte AEAD key");
        cipher
            .encrypt(
                chacha20poly1305::XNonce::from_slice(nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .expect("AEAD seal")
    }

    fn aead_open(
        &self,
        key: &[u8],
        nonce: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Option<Vec<u8>> {
        use chacha20poly1305::aead::{Aead, KeyInit, Payload};
        let cipher = chacha20poly1305::XChaCha20Poly1305::new_from_slice(key).ok()?;
        cipher
            .decrypt(
                chacha20poly1305::XNonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AeadVector, Fixture, VectorOutcome, XWingVector, run_aead, run_xwing};

    fn shipped_vectors() -> Vec<XWingVector> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("xwing-draft-11-"))
            })
            .collect();
        paths.sort();
        paths
            .iter()
            .map(|p| {
                let text = std::fs::read_to_string(p).unwrap();
                XWingVector::from_fixture(&Fixture::parse(&text).unwrap()).unwrap()
            })
            .collect()
    }

    use std::path::PathBuf;

    /// The Task C acceptance check: every shipped draft-11 vector must
    /// decapsulate (`Match`) under a backend built from its own `sk`, its
    /// `pk` must equal the backend's expanded encapsulation key, and
    /// derandomized encapsulation from its `eseed` field must reproduce
    /// `ct`/`ss`. (The shipped `eseed` values are read from the draft text
    /// by the qualification run and held in the test constants below.)
    /// `eseed` values from draft-11 Appendix C, in fixture order.
    const ESEEDS: [&str; 3] = [
        "3cb1eea988004b93103cfb0aeefd2a686e01fa4a58e8a3639ca8a1e3f9ae57e235b8cc873c23dc62b8d260169afa2f75ab916a58d974918835d25e6a435085b2",
        "17cda7cfad765f5623474d368ccca8af0007cd9f5e4c849f167a580b14aabdefaee7eef47cb0fca9767be1fda69419dfb927e9df07348b196691abaeb580b32d",
        "22a96188d032675c8ac850933c7aff1533b94c834adbb69c6115bad4692d8619f90b0cdf8a7b9c264029ac185b70b83f2801f2f4b3f70c593ea3aeeb613a7f1b",
    ];

    #[test]
    fn draft11_vectors_match() {
        let vectors = shipped_vectors();
        assert_eq!(vectors.len(), 3, "expected the three Appendix C vectors");
        for (vector, eseed_hex) in vectors.iter().zip(ESEEDS) {
            let sk: [u8; 32] = vector
                .sk
                .clone()
                .expect("real vectors carry sk")
                .try_into()
                .unwrap();
            let backend = XWingBackend::from_sk(&sk);
            assert_eq!(
                backend.encapsulation_key(),
                vector.pk,
                "pk derivation from sk must match the draft vector"
            );
            assert_eq!(
                run_xwing(std::slice::from_ref(vector), Some(&backend)),
                vec![VectorOutcome::Match]
            );
            // Encapsulation side: EncapsulateDerand(pk, eseed) must reproduce
            // the draft's ct and ss exactly (draft §5.4.1).
            let eseed_bytes = crate::decode_hex(eseed_hex).expect("eseed hex");
            let eseed: [u8; 64] = eseed_bytes.try_into().unwrap();
            let (ct, ss) = XWingBackend::encapsulate_derand(&vector.pk, &eseed);
            assert_eq!(ct, vector.ct, "derandomized encapsulation ct");
            assert_eq!(ss.to_vec(), vector.ss, "derandomized encapsulation ss");
        }
    }

    #[test]
    fn aead_sample_vector_matches_through_backend() {
        // The shipped AEAD fixture is shape-only (zero key material with a
        // fabricated tag), so it must NOT match: this pins that the harness
        // distinguishes shape success from crypto success. The normative
        // draft-A.3 vector is checked in wavefunction-crypto's own tests.
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/sample-aead-shapes.kat"
        );
        let text = std::fs::read_to_string(dir).unwrap();
        let vector = AeadVector::from_fixture(&Fixture::parse(&text).unwrap()).unwrap();
        let backend = XWingBackend::from_sk(&[0u8; 32]);
        assert_eq!(
            run_aead(std::slice::from_ref(&vector), Some(&backend)),
            vec![VectorOutcome::Mismatch("aead seal")]
        );
    }
}
