//! Emit `.wavefunction` size accounting as JSON for the CI evidence artifact.
//!
//! Non-cryptographic: this prints the format's byte accounting and budget
//! verdicts so the design's §13 envelope-size measurement has a deterministic,
//! reproducible record. Exits non-zero if any budget fails.

use holonomy_v7_wavefunction_size as size;

fn main() {
    let mut failed = 0usize;

    // Primitive and framing constants.
    println!(
        "{{\"type\":\"constants\",\"magic\":\"{}\",\"header_fixed_len\":{},\"passphrase_slot_len\":{},\"recipient_slot_len\":{},\"record_frame_len\":{},\"aad_len\":{},\"aead_nonce_len\":{},\"aead_tag_len\":{},\"xwing_ciphertext_len\":{},\"record_plaintext_target\":{},\"record_plaintext_max\":{}}}",
        std::str::from_utf8(&size::FILE_MAGIC[..]).unwrap(),
        size::HEADER_FIXED_LEN,
        size::PASSPHRASE_SLOT_LEN,
        size::RECIPIENT_SLOT_LEN,
        size::RECORD_FRAME_LEN,
        size::AAD_LEN,
        size::AEAD_NONCE_LEN,
        size::AEAD_TAG_LEN,
        size::XWING_CIPHERTEXT_LEN,
        size::TARGET_RECORD_PLAINTEXT,
        size::MAX_RECORD_PLAINTEXT,
    );

    // Concrete file sizes for representative documents.
    for payload in [1024usize, 64 * 1024, 1024 * 1024, 10 * 1024 * 1024] {
        for slots in [0usize, 1] {
            println!(
                "{{\"type\":\"file\",\"payload\":{},\"recipient_slots\":{},\"header_bytes\":{},\"records\":{},\"file_bytes\":{},\"overhead_bytes\":{}}}",
                payload,
                slots,
                size::header_len(slots),
                size::record_count_for_payload(payload),
                size::compacted_file_len(payload, slots),
                size::compacted_overhead(payload, slots),
            );
        }
    }

    // Budget verdicts.
    for check in size::evaluate_budgets() {
        if !check.passes() {
            failed += 1;
        }
        println!(
            "{{\"type\":\"budget\",\"name\":\"{}\",\"measured\":{},\"budget\":{},\"pass\":{}}}",
            check.name,
            check.measured,
            check.budget,
            check.passes()
        );
    }

    if failed > 0 {
        eprintln!("FAIL: {failed} wavefunction size budget(s) exceeded");
        std::process::exit(1);
    }
    println!("{{\"type\":\"result\",\"budgets_failed\":0}}");
}
