//! Update check and updater: the parts without UI (see update_view.rs for the rest).
//!
//! Once a day Membrane fetches `latest.json` and `latest.json.sig` from the newest published
//! GitHub release (packaging/update/latest.sh writes them). The manifest is signed with
//! Ed25519; its public key is built in here, so a changed manifest or a changed package is
//! refused. Nothing about the user is sent: the request is a plain download.
//!
//! - Windows: the installer is downloaded, its SHA-256 checked against the manifest, and run
//!   as `setup.exe /S /RELAUNCH` once Membrane has quit. It is per user, so no UAC prompt;
//!   it starts Membrane again with `--after-update`.
//! - Debian, installed from the .deb: the package brings Membrane's apt source
//!   (packaging/linux/membrane.sources), so "Update now" runs apt through pkexec (the system
//!   asks for the password) and starts Membrane again.
//! - Anything else (a build run from the source tree, the source switched off): the app only
//!   says a new version exists and opens the release page.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

/// Ed25519 public key of the release signing key (repository secret UPDATE_SIGNING_KEY).
const PUBLIC_KEY: [u8; 32] = [
    0xdb, 0x90, 0xd0, 0xed, 0xee, 0xc4, 0xb7, 0x02, 0x70, 0x50, 0x1e, 0x53, 0xcb, 0xb9, 0xb5, 0x0d,
    0x58, 0x31, 0x3e, 0x1c, 0x3b, 0xb5, 0x34, 0x03, 0x36, 0xe1, 0xff, 0xbb, 0x7b, 0xe5, 0x3c, 0xf4,
];

/// Where the newest published release keeps its manifest. In debug builds only,
/// `MEMBRANE_UPDATE_URL` replaces the folder (test aid: a local server with a test manifest
/// and `MEMBRANE_UPDATE_KEY`). Release builds always use this address and `PUBLIC_KEY`.
const RELEASES: &str = "https://github.com/Nukvah/membrane/releases/latest/download/";

/// The largest manifest or signature read; real ones are about 1 KB.
const MAX_MANIFEST: usize = 1 << 20;

/// The version this program is.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// This version's release notes (docs/releases/VERSION.md), for What's new after an update:
/// the manifest that offered the update is gone by then.
const OWN_NOTES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/releases/",
    env!("CARGO_PKG_VERSION"),
    ".md"
));

/// The `- ` lines of a release notes file, up to six, as packaging/update/latest.sh takes them.
pub fn note_lines(md: &str) -> Vec<String> {
    md.lines()
        .filter_map(|l| l.strip_prefix("- "))
        .map(|l| l.trim().to_owned())
        .take(6)
        .collect()
}

/// What's new in the running version.
pub fn own_notes() -> Vec<String> {
    note_lines(OWN_NOTES)
}

/// The release page of the running version.
pub fn own_page() -> String {
    format!("https://github.com/Nukvah/membrane/releases/tag/v{VERSION}")
}

/// The apt source the .deb installs.
pub const APT_SOURCE: &str = "/etc/apt/sources.list.d/membrane.sources";

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    /// "2026-12-20"
    #[serde(default)]
    pub date: String,
    /// A few short lines for the What's new dialog.
    #[serde(default)]
    pub notes: Vec<String>,
    /// The release page.
    pub page: String,
    pub windows: Asset,
    pub deb: Asset,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// How this copy of Membrane gets updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The per-user installer.
    Windows,
    /// apt, through Membrane's package source.
    Apt,
    /// Only tell; the user downloads the new version.
    Manual,
}

pub fn kind() -> Kind {
    // Test aid (debug builds): pretend to be installed one way or the other.
    match test_override("MEMBRANE_TEST_UPDATE_KIND").as_deref() {
        Some("windows") => return Kind::Windows,
        Some("apt") => return Kind::Apt,
        Some("manual") => return Kind::Manual,
        _ => {}
    }
    if cfg!(windows) {
        // Only an installed copy: one run from a build folder has nothing to replace.
        let installed = std::env::current_exe().ok().is_some_and(|exe| {
            std::env::var_os("LOCALAPPDATA").is_some_and(|local| {
                exe.starts_with(Path::new(&local).join("Programs").join("Membrane"))
            })
        });
        return if installed || test_override("MEMBRANE_UPDATE_URL").is_some() {
            Kind::Windows
        } else {
            Kind::Manual
        };
    }
    let packaged = std::env::current_exe().is_ok_and(|e| e == Path::new("/usr/bin/membrane"));
    if packaged && apt_source() == Some(true) {
        Kind::Apt
    } else {
        Kind::Manual
    }
}

/// Whether the package source is there and switched on; `None` when it isn't installed.
pub fn apt_source() -> Option<bool> {
    let text = std::fs::read_to_string(APT_SOURCE).ok()?;
    let off = text.lines().any(|l| {
        let l = l.trim().to_ascii_lowercase();
        l.starts_with("enabled:") && l.ends_with("no")
    });
    Some(!off)
}

/// "0.10.2" → (0, 10, 2). A suffix ("-rc1") counts as older than the plain version.
fn parse(v: &str) -> Option<(u64, u64, u64, bool)> {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let a = it.next()??;
    let b = it.next().unwrap_or(Some(0))?;
    let c = it.next().unwrap_or(Some(0))?;
    Some((a, b, c, !pre))
}

/// `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// A test override from the environment, read in debug builds only: in a release build
/// anyone who could set the variable could serve an update the app accepts.
fn test_override(name: &str) -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var(name).ok()
    } else {
        None
    }
}

fn base_url() -> String {
    test_override("MEMBRANE_UPDATE_URL").unwrap_or_else(|| RELEASES.into())
}

fn public_key() -> Vec<u8> {
    use base64::Engine;
    test_override("MEMBRANE_UPDATE_KEY")
        .and_then(|k| {
            base64::engine::general_purpose::STANDARD
                .decode(k.trim())
                .ok()
        })
        .unwrap_or_else(|| PUBLIC_KEY.to_vec())
}

/// Check the manifest's signature and read it.
pub fn verify(json: &[u8], sig_b64: &str) -> anyhow::Result<Manifest> {
    verify_with(&public_key(), json, sig_b64)
}

fn verify_with(key: &[u8], json: &[u8], sig_b64: &str) -> anyhow::Result<Manifest> {
    use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
    use base64::Engine;
    let sig = base64::engine::general_purpose::STANDARD
        .decode(sig_b64.trim())
        .context("signature is not base64")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(json, &sig)
        .map_err(|_| anyhow::anyhow!("the update's signature does not match"))?;
    Ok(serde_json::from_slice(json)?)
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("Membrane/{VERSION}"))
        .connect_timeout(Duration::from_secs(20))
        .build()?)
}

/// Fetch and check the newest release's manifest. Blocks: call on a thread.
pub fn fetch() -> anyhow::Result<Manifest> {
    let base = base_url();
    runtime()?.block_on(async {
        let client = client()?;
        let get = |name: &'static str| {
            let req = client
                .get(format!("{base}{name}"))
                .timeout(Duration::from_secs(30));
            async move {
                let resp = req.send().await?;
                if !resp.status().is_success() {
                    bail!("{name}: {}", resp.status());
                }
                membrane_core::fetch::read(resp, MAX_MANIFEST).await
            }
        };
        let json = get("latest.json").await?;
        let sig = get("latest.json.sig").await?;
        verify(&json, &String::from_utf8_lossy(&sig))
    })
}

/// Download `asset` into `dir`, checking size and SHA-256. `progress(done, total)` is called
/// as it goes. Blocks: call on a thread.
pub fn download(asset: &Asset, dir: &Path, progress: impl Fn(u64, u64)) -> anyhow::Result<PathBuf> {
    let name = asset
        .url
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("update");
    // Only a plain file name, so a manifest can't point the download outside `dir`.
    if name.contains(['\\', ':']) || name.starts_with('.') {
        bail!("odd file name in the manifest");
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    if path.exists() && sha256_file(&path).is_ok_and(|h| h.eq_ignore_ascii_case(&asset.sha256)) {
        return Ok(path);
    }
    let part = dir.join(format!("{name}.part"));
    runtime()?.block_on(async {
        let mut resp = client()?
            .get(&asset.url)
            .timeout(Duration::from_secs(600))
            .send()
            .await?;
        if !resp.status().is_success() {
            bail!("download: {}", resp.status());
        }
        let mut file = std::fs::File::create(&part)?;
        let mut done = 0u64;
        while let Some(chunk) = resp.chunk().await? {
            done += chunk.len() as u64;
            if done > asset.size {
                bail!("the download is larger than the manifest says");
            }
            file.write_all(&chunk)?;
            progress(done, asset.size);
        }
        file.sync_all()?;
        Ok(())
    })?;
    let hash = sha256_file(&part)?;
    if !hash.eq_ignore_ascii_case(&asset.sha256) {
        let _ = std::fs::remove_file(&part);
        bail!("the download does not match the signed manifest");
    }
    std::fs::rename(&part, &path)?;
    Ok(path)
}

fn sha256_file(path: &Path) -> anyhow::Result<String> {
    use std::io::Read;
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(ctx
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Remove downloads of other versions (and unfinished ones).
pub fn clean(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if keep.is_some_and(|k| k == e.path()) {
            continue;
        }
        let _ = std::fs::remove_file(e.path());
    }
}

/// Start the installer silently, detached. `relaunch`: it opens Membrane again afterwards.
/// It may have been downloaded days ago, so its SHA-256 is checked once more.
pub fn run_installer(path: &Path, sha256: &str, relaunch: bool) -> anyhow::Result<()> {
    if !sha256_file(path)?.eq_ignore_ascii_case(sha256) {
        bail!("the installer changed after it was downloaded");
    }
    let mut cmd = std::process::Command::new(path);
    cmd.arg("/S");
    if relaunch {
        cmd.arg("/RELAUNCH");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    cmd.spawn()
        .with_context(|| format!("starting {}", path.display()))?;
    Ok(())
}

/// Start Membrane again (after apt replaced it): the new one waits for this one to quit.
pub fn relaunch() -> anyhow::Result<()> {
    let exe = if cfg!(windows) {
        std::env::current_exe()?
    } else {
        // The running file was replaced; start the one on disk now.
        PathBuf::from("/usr/bin/membrane")
    };
    std::process::Command::new(exe)
        .arg("--after-update")
        .spawn()?;
    Ok(())
}

/// What pkexec's exit code means for the user.
fn pkexec_problem(code: Option<i32>) -> String {
    match code {
        Some(126) => "The password prompt was closed, so nothing was installed.".into(),
        Some(127) => "Your password wasn't accepted, so nothing was installed.".into(),
        Some(c) => format!("apt stopped with code {c}. Try Software updates instead."),
        None => "apt was stopped.".into(),
    }
}

/// Upgrade only Membrane through its package source; the system asks for the password.
/// Blocks: call on a thread.
pub fn apt_upgrade() -> Result<(), String> {
    // Refresh only Membrane's source, so a slow or broken other source doesn't get in the way.
    let script = format!(
        "apt-get update -o Dir::Etc::sourcelist={APT_SOURCE} -o Dir::Etc::sourceparts=- \
         -o APT::Get::List-Cleanup=0 && DEBIAN_FRONTEND=noninteractive apt-get install -y \
         --only-upgrade -o Dpkg::Options::=--force-confold membrane"
    );
    run_pkexec(&script)
}

/// Switch the package source on or off (`Enabled:` in its file). Blocks: call on a thread.
pub fn set_apt_source(on: bool) -> Result<(), String> {
    let value = if on { "yes" } else { "no" };
    let script = format!(
        "if grep -qi '^Enabled:' {APT_SOURCE}; then sed -i 's/^[Ee]nabled:.*/Enabled: {value}/' {APT_SOURCE}; \
         else echo 'Enabled: {value}' >> {APT_SOURCE}; fi"
    );
    run_pkexec(&script)
}

fn run_pkexec(script: &str) -> Result<(), String> {
    let status = std::process::Command::new("pkexec")
        .args(["/bin/sh", "-c", script])
        .status()
        .map_err(|e| format!("Couldn't ask for the password (pkexec: {e})."))?;
    if status.success() {
        Ok(())
    } else {
        Err(pkexec_problem(status.code()))
    }
}

/// What the updater keeps between runs, in `<state>/update.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memo {
    /// Last successful check, Unix seconds.
    pub last_check: i64,
    /// A version the user chose to skip.
    pub skipped: String,
    /// The version that last ran, to say "Updated to …" once after an update.
    pub seen: String,
}

impl Memo {
    pub fn load(state: Option<&Path>) -> Self {
        state
            .and_then(|d| std::fs::read_to_string(d.join("update.toml")).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, state: Option<&Path>) {
        let Some(dir) = state else { return };
        if let Ok(text) = toml::to_string(self) {
            let _ = std::fs::write(dir.join("update.toml"), text);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_notes_are_the_release_lines() {
        assert_eq!(
            super::note_lines("# Membrane 9.9.9\n\n- One thing\n- Another  \nNot a note\n"),
            ["One thing", "Another"]
        );
        let own = super::own_notes();
        assert!(
            !own.is_empty() && own.len() <= 6,
            "docs/releases/{}.md has no - lines",
            super::VERSION
        );
    }

    use super::*;

    #[test]
    fn versions_compare() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.99.1"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0-rc1", "0.1.0"));
        assert!(is_newer("0.1.0", "0.1.0-rc1"));
        assert!(!is_newer("nonsense", "0.1.0"));
    }

    #[test]
    fn signature_is_checked() {
        // Signed with a throwaway key.
        use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
        let rng = aws_lc_rs::rand::SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let key = pair.public_key().as_ref();
        let json = br#"{"version":"9.0.0","page":"p","windows":{"url":"u","size":1,"sha256":"00"},"deb":{"url":"u","size":1,"sha256":"00"}}"#;
        use base64::Engine;
        let sig = base64::engine::general_purpose::STANDARD.encode(pair.sign(json).as_ref());
        assert_eq!(verify_with(key, json, &sig).unwrap().version, "9.0.0");
        let mut changed = json.to_vec();
        changed[13] = b'8';
        assert!(verify_with(key, &changed, &sig).is_err());
        // The real key doesn't accept the throwaway signature.
        assert!(verify(json, &sig).is_err());
    }

    #[test]
    fn a_changed_installer_does_not_run() {
        let path = std::env::temp_dir().join(format!("membrane-setup-{}", std::process::id()));
        std::fs::write(&path, "not the installer").unwrap();
        let e = run_installer(&path, &"0".repeat(64), false).unwrap_err();
        assert!(e.to_string().contains("changed"), "{e}");
        let _ = std::fs::remove_file(path);
    }

    /// The test overrides work in a debug build and are ignored in a release build
    /// (`cargo test --release`, as CI runs it).
    #[test]
    fn overrides_only_in_debug_builds() {
        let url = "http://127.0.0.1:1/";
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        // SAFETY: tests in this module are the only ones reading the variables.
        unsafe { std::env::set_var("MEMBRANE_UPDATE_URL", url) };
        unsafe { std::env::set_var("MEMBRANE_UPDATE_KEY", key) };
        let (got_url, got_key) = (base_url(), public_key());
        unsafe { std::env::remove_var("MEMBRANE_UPDATE_URL") };
        unsafe { std::env::remove_var("MEMBRANE_UPDATE_KEY") };
        if cfg!(debug_assertions) {
            assert_eq!(got_url, url);
            assert_eq!(got_key, vec![0u8; 32]);
        } else {
            assert_eq!(got_url, RELEASES);
            assert_eq!(got_key, PUBLIC_KEY.to_vec());
        }
    }
}
