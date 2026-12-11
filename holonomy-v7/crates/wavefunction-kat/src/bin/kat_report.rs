//! Validate every `.wavefunction` KAT fixture found in a directory and emit a
//! JSON report. Non-cryptographic: with no backend wired in, this checks
//! fixture shape only. Exits non-zero if any fixture is malformed or a vector
//! has the wrong size, so CI catches a bad fixture immediately.
//!
//! Usage: `wavefunction-kat-report <dir-or-file> [--pinned-draft N]`

use holonomy_v7_wavefunction_kat as kat;
use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args().skip(1);
    let target = match args.next() {
        Some(path) => PathBuf::from(path),
        None => {
            eprintln!("usage: wavefunction-kat-report <dir-or-file> [--pinned-draft N]");
            std::process::exit(2);
        }
    };
    let mut pinned_draft: Option<u64> = None;
    while let Some(arg) = args.next() {
        if arg == "--pinned-draft" {
            pinned_draft = args.next().and_then(|value| value.parse().ok());
        }
    }

    let files = match collect_fixtures(&target) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("FAIL: cannot read {target:?}: {error}");
            std::process::exit(2);
        }
    };

    let mut failures = 0usize;
    let mut checked = 0usize;
    for path in &files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                report_error(path, &format!("read error: {error}"));
                failures += 1;
                continue;
            }
        };
        let fixture = match kat::Fixture::parse(&text) {
            Ok(fixture) => fixture,
            Err(error) => {
                report_error(path, &error.to_string());
                failures += 1;
                continue;
            }
        };
        checked += 1;
        match fixture.kind().as_str() {
            "xwing" => match kat::XWingVector::from_fixture(&fixture) {
                Ok(vector) => {
                    let draft_ok = pinned_draft
                        .map(|pinned| vector.matches_pinned_draft(pinned))
                        .unwrap_or(true);
                    println!(
                        "{{\"type\":\"vector\",\"file\":\"{}\",\"kind\":\"xwing\",\"draft\":{},\"pinned_draft_ok\":{},\"pk_len\":{},\"ct_len\":{},\"ss_len\":{},\"outcome\":\"shape_ok\"}}",
                        display(path),
                        vector.draft,
                        draft_ok,
                        vector.pk.len(),
                        vector.ct.len(),
                        vector.ss.len(),
                    );
                    if !draft_ok {
                        report_error(path, "draft revision does not match the pinned revision");
                        failures += 1;
                    }
                }
                Err(error) => {
                    report_error(path, &error.to_string());
                    failures += 1;
                }
            },
            "aead" => match kat::AeadVector::from_fixture(&fixture) {
                Ok(vector) => {
                    println!(
                        "{{\"type\":\"vector\",\"file\":\"{}\",\"kind\":\"aead\",\"pt_len\":{},\"ct_len\":{},\"outcome\":\"shape_ok\"}}",
                        display(path),
                        vector.plaintext.len(),
                        vector.ciphertext.len(),
                    );
                }
                Err(error) => {
                    report_error(path, &error.to_string());
                    failures += 1;
                }
            },
            other => {
                report_error(path, &format!("unknown kind `{other}`"));
                failures += 1;
            }
        }
    }

    println!(
        "{{\"type\":\"result\",\"fixtures\":{},\"checked\":{},\"failures\":{},\"backend\":\"none\"}}",
        files.len(),
        checked,
        failures
    );
    if failures > 0 {
        std::process::exit(1);
    }
}

fn report_error(path: &Path, message: &str) {
    let escaped = message.replace('\\', "\\\\").replace('"', "\\\"");
    eprintln!("FAIL [{}]: {escaped}", display(path));
}

fn display(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn collect_fixtures(target: &Path) -> std::io::Result<Vec<PathBuf>> {
    if target.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(target)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .map(|ext| ext == "kat")
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    Ok(files)
}
