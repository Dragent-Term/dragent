//! Upload-based provisioning fallback: when the machine cannot download
//! the runtime release itself (no outbound internet, GitHub unreachable,
//! no curl/wget), the desktop downloads the matching verified binary,
//! streams it over the existing SSH connection, and the machine installs
//! it under the same lock, preflight and checksum rules as a download.
//! The caller then runs the normal provision script, which finds the
//! binary in place, enables autostart and starts the daemon.
use super::{install, quote, Secret, SshHost, MIN_GLIBC};
use crate::protocol::PROTOCOL_VERSION;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Release file name for one remote platform, e.g. `dragent-host-linux-x86_64`.
pub(crate) fn release_asset(os: &str, arch: &str) -> String {
    format!("dragent-host-{os}-{arch}")
}

/// Cache folder for downloaded release binaries on this device.
pub(crate) fn cache_dir() -> PathBuf {
    dragent_paths::home()
        .join("remote-cache")
        .join(format!("v{PROTOCOL_VERSION}"))
}

/// Map `uname -sm` output to release `(os, arch)`, the same spellings the
/// install script detects on the machine.
pub(crate) fn platform_from_uname(uname_sm: &str) -> Result<(String, String), String> {
    let mut words = uname_sm.split_whitespace();
    let os = match words.next() {
        Some("Linux") => "linux",
        Some("Darwin") => "macos",
        other => {
            return Err(format!(
                "Remote hosts require Linux or macOS (this machine reports {})",
                other.unwrap_or("nothing")
            ))
        }
    };
    let arch = match words.next() {
        Some("x86_64" | "amd64") => "x86_64",
        Some("aarch64" | "arm64") => "arm64",
        other => {
            return Err(format!(
                "Unsupported remote architecture ({})",
                other.unwrap_or("unknown")
            ))
        }
    };
    Ok((os.into(), arch.into()))
}

/// SHA-256 of `bytes` as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// The expected digest in a `.sha256` release file (its first field).
pub(crate) fn parse_sha256_file(text: &str) -> Option<String> {
    let digest = text.split_whitespace().next()?;
    (digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| digest.to_ascii_lowercase())
}

/// Download `url` to `path` with this device's curl (wget fallback),
/// atomically via a sibling temp file.
fn download(url: &str, path: &Path) -> Result<(), String> {
    let tmp = path.with_extension(format!("part-{}", std::process::id()));
    let fetched = (|| {
        for (program, args) in [
            (
                "curl",
                vec![
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--location",
                    "--proto",
                    "=https",
                    "--max-time",
                    "180",
                ],
            ),
            ("wget", vec!["--quiet", "--https-only", "--timeout=180"]),
        ] {
            let mut command = Command::new(program);
            command
                .args(&args)
                .arg(url)
                .arg(if program == "curl" { "-o" } else { "-O" })
                .arg(&tmp)
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            match command.output() {
                Ok(output) if output.status.success() => return Ok(()),
                Ok(output) => {
                    let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    let _ = std::fs::remove_file(&tmp);
                    return Err(if detail.is_empty() {
                        format!("download failed ({program} exited {})", output.status)
                    } else {
                        detail
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Err("this device has neither curl nor wget to download the runtime".into())
    })();
    if fetched.is_ok() {
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    fetched
}

/// Ensure the verified release binary for `(os, arch)` is in the local
/// cache; returns its path and digest. A cache entry whose digest no
/// longer matches its recorded `.sha256` is re-downloaded, never trusted.
pub(crate) fn ensure_cached(cdn: &str, os: &str, arch: &str) -> Result<(PathBuf, String), String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let asset = release_asset(os, arch);
    let binary = dir.join(&asset);
    let recorded = dir.join(format!("{asset}.sha256"));
    if binary.is_file() && recorded.is_file() {
        if let (Ok(text), Ok(bytes)) = (std::fs::read_to_string(&recorded), std::fs::read(&binary))
        {
            if let Some(expected) = parse_sha256_file(&text) {
                if sha256_hex(&bytes) == expected {
                    return Ok((binary, expected));
                }
            }
        }
    }
    let base = format!(
        "{}/v{}/{}",
        cdn.trim_end_matches('/'),
        env!("CARGO_PKG_VERSION"),
        asset
    );
    download(&base, &binary)?;
    download(&format!("{base}.sha256"), &recorded)?;
    let text = std::fs::read_to_string(&recorded).map_err(|e| e.to_string())?;
    let expected =
        parse_sha256_file(&text).ok_or("the downloaded checksum file is not a SHA-256 digest")?;
    let bytes = std::fs::read(&binary).map_err(|e| e.to_string())?;
    if sha256_hex(&bytes) != expected {
        let _ = std::fs::remove_file(&binary);
        let _ = std::fs::remove_file(&recorded);
        return Err("the downloaded runtime failed its checksum on this device".into());
    }
    Ok((binary, expected))
}

/// The remote half of an upload: preflight, glibc gate and install lock
/// (the shared fragments), then bytes from stdin into staging, verified
/// against `expected` digest, and moved into the versioned bin path.
pub(crate) fn upload_install_script(expected_digest: &str) -> String {
    format!(
        r##"set -eu
{preflight}case "$(uname -s)" in Linux) os=linux;; Darwin) os=macos;; *) echo 'Remote hosts require Linux or macOS' >&2; exit 1;; esac
{glibc}{lock}staging=$(mktemp -d "$HOME/.dragent/remote/bin/install.XXXXXX")
trap 'rm -rf "$staging" "$lockdir"' EXIT
cat > "$staging/dragent-host"
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$staging/dragent-host" | awk '{{print $1}}')
else
  actual=$(shasum -a 256 "$staging/dragent-host" | awk '{{print $1}}')
fi
if [ "$actual" != {expected} ]; then
  echo "The uploaded Dragent runtime failed its checksum on this machine (expected {expected}, got $actual)" >&2
  exit 1
fi
chmod 700 "$staging/dragent-host"
mkdir -p "$HOME/.dragent/remote/bin/v{protocol}"
mv "$staging/dragent-host" "$HOME/.dragent/remote/bin/v{protocol}/dragent-host"
"##,
        preflight = install::preflight_snippet(),
        glibc = install::glibc_snippet(MIN_GLIBC),
        lock = install::install_lock_snippet(),
        expected = quote(expected_digest),
        protocol = PROTOCOL_VERSION,
    )
}

/// Run `script` on the machine with `file` as stdin, collecting bounded
/// output like [`super::SshHost::exec`] but streaming a file upload.
fn exec_upload(
    host: &SshHost,
    script: &str,
    secret: Option<&Secret>,
    file: &Path,
) -> Result<Vec<u8>, String> {
    let mut command = host.command_with_secret(secret)?;
    command
        .arg("--")
        .arg(&host.host)
        .arg(format!("sh -c {}", quote(script)))
        .stdin(std::fs::File::open(file).map_err(|e| e.to_string())?)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = Read::take(&mut pipe, 4 * 1024 * 1024).read_to_end(&mut bytes);
            bytes
        })
    };
    let out = read(Box::new(stdout));
    let err = read(Box::new(stderr));
    let deadline = Instant::now() + Duration::from_secs(300);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Uploading the workspace runtime timed out".into());
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "SSH {}: {}",
            host.label(),
            String::from_utf8_lossy(&stderr).trim()
        ));
    }
    Ok(stdout)
}

/// Stream the verified release binary to a machine that cannot download
/// it itself. On success the managed bin path holds the runtime and the
/// caller's ordinary provision script finishes the install.
pub(crate) fn install_via_upload(
    host: &SshHost,
    secret: Option<&Secret>,
    cdn: &str,
    _scope: &str,
) -> Result<(), String> {
    let probe = host.exec("uname -sm", secret)?;
    let (os, arch) = platform_from_uname(&String::from_utf8_lossy(&probe))?;
    let (binary, digest) = ensure_cached(cdn, &os, &arch)?;
    let script = upload_install_script(&digest);
    exec_upload(host, &script, secret, &binary)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn uname_spellings_map_to_release_assets() {
        assert_eq!(
            platform_from_uname("Linux x86_64\n").unwrap(),
            ("linux".into(), "x86_64".into())
        );
        assert_eq!(
            platform_from_uname("Linux aarch64").unwrap(),
            ("linux".into(), "arm64".into())
        );
        assert_eq!(
            platform_from_uname("Darwin arm64").unwrap(),
            ("macos".into(), "arm64".into())
        );
        assert!(platform_from_uname("FreeBSD amd64").is_err());
        assert!(platform_from_uname("Linux ppc64le").is_err());
        assert_eq!(release_asset("linux", "arm64"), "dragent-host-linux-arm64");
        assert!(cache_dir().ends_with(format!("v{PROTOCOL_VERSION}")));
    }

    #[test]
    fn digests_parse_and_match() {
        // `printf '' | sha256sum`
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256_hex(b""), empty);
        assert_eq!(
            parse_sha256_file(&format!("{empty}  dragent-host\n")),
            Some(empty.into())
        );
        assert_eq!(parse_sha256_file("not a digest"), None);
        assert_eq!(parse_sha256_file(""), None);
    }

    #[test]
    fn upload_script_fences_verifies_and_installs() {
        let script = upload_install_script(&"0".repeat(64));
        for needle in [
            "install.lock",
            "cat > \"$staging/dragent-host\"",
            "failed its checksum on this machine",
            &format!("bin/v{PROTOCOL_VERSION}/dragent-host"),
            "glibc",
            "writable home directory",
        ] {
            assert!(script.contains(needle), "missing {needle}:\n{script}");
        }
        let status = Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .status()
            .unwrap();
        assert!(status.success(), "upload script does not parse");
    }

    #[test]
    fn upload_script_installs_verified_bytes_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("dragent-upload-{}", std::process::id()));
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let payload = b"fake runtime bytes\n";
        let digest = sha256_hex(payload);
        let script = upload_install_script(&digest);
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .env("HOME", &home)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write;
                child.stdin.take().unwrap().write_all(payload).unwrap();
                child.wait_with_output()
            })
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let installed = home.join(format!(
            ".dragent/remote/bin/v{PROTOCOL_VERSION}/dragent-host"
        ));
        assert_eq!(std::fs::read(&installed).unwrap(), payload);
        assert_eq!(
            std::fs::metadata(&installed).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // Wrong bytes never replace an install: a second, corrupt upload
        // fails its checksum and the good binary stays.
        let wrong = upload_install_script(&"0".repeat(64));
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&wrong)
            .env("HOME", &home)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write;
                child.stdin.take().unwrap().write_all(payload).unwrap();
                child.wait_with_output()
            })
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("failed its checksum"));
        assert_eq!(std::fs::read(&installed).unwrap(), payload);
        std::fs::remove_dir_all(root).unwrap();
    }
}
