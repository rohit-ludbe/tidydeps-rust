//! Signs the manifest the app's updater reads (`latest.json` + `latest.json.sig`).
//!
//!   update-sign keygen <secret-file>
//!       New Ed25519 key. Writes the secret seed (hex) to <secret-file> and prints the
//!       public key to paste into PUBLIC_KEY in the app's src/update.rs.
//!
//!   UPDATE_SIGNING_KEY=<hex> update-sign manifest <version> <base-url> <out-dir> macos=<file> windows=<file>
//!       Writes <out-dir>/latest.json (version, and per platform the file's URL and SHA-256)
//!       and <out-dir>/latest.json.sig (hex Ed25519 signature over latest.json's exact bytes).

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::path::Path;
use std::process::exit;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 2 => keygen(Path::new(&args[1])),
        Some("manifest") if args.len() >= 5 => manifest(&args[1], &args[2], Path::new(&args[3]), &args[4..]),
        _ => fail("usage: update-sign keygen <secret-file> | update-sign manifest <version> <base-url> <out-dir> <platform>=<file>..."),
    }
}

fn keygen(out: &Path) {
    if out.exists() {
        fail(&format!("{} already exists; refusing to overwrite a signing key", out.display()));
    }
    let mut seed = [0u8; 32];
    SystemRandom::new().fill(&mut seed).unwrap_or_else(|_| fail("no system randomness"));
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    std::fs::write(out, hex(&seed) + "\n").unwrap_or_else(|e| fail(&format!("write {}: {e}", out.display())));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o600));
    }
    println!("{}", hex(pair.public_key().as_ref()));
}

fn manifest(version: &str, base: &str, out_dir: &Path, files: &[String]) {
    let seed = std::env::var("UPDATE_SIGNING_KEY").unwrap_or_else(|_| fail("UPDATE_SIGNING_KEY is not set"));
    let seed = unhex(seed.trim()).filter(|s| s.len() == 32).unwrap_or_else(|| fail("UPDATE_SIGNING_KEY must be 64 hex characters"));
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();

    let mut doc = serde_json::Map::new();
    doc.insert("version".into(), version.into());
    for f in files {
        let (platform, path) = f.split_once('=').unwrap_or_else(|| fail(&format!("expected <platform>=<file>, got {f}")));
        let bytes = std::fs::read(path).unwrap_or_else(|e| fail(&format!("read {path}: {e}")));
        let name = Path::new(path).file_name().unwrap().to_string_lossy();
        doc.insert(
            platform.into(),
            serde_json::json!({ "url": format!("{}/{name}", base.trim_end_matches('/')), "sha256": hex(digest(&SHA256, &bytes).as_ref()), "size": bytes.len() }),
        );
    }
    let json = serde_json::to_vec_pretty(&doc).unwrap();
    let sig = pair.sign(&json);
    std::fs::create_dir_all(out_dir).unwrap();
    std::fs::write(out_dir.join("latest.json"), &json).unwrap();
    std::fs::write(out_dir.join("latest.json.sig"), hex(sig.as_ref())).unwrap();
    println!("{}", String::from_utf8_lossy(&json));
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn fail(msg: &str) -> ! {
    eprintln!("update-sign: {msg}");
    exit(1)
}
