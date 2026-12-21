//! Shared shell fragments for installing the remote runtime: the install
//! lock, preflight checks, the glibc gate and user-level autostart. The
//! download script ([`super`] `provision_script_scoped`) and the upload
//! fallback (`super::upload`) embed the same fragments so both paths fence
//! and check identically. Every fragment is plain POSIX `sh` for the
//! remote login shell and must stay idempotent.

/// Directory whose existence is the install lock. `mkdir` is atomic on
/// POSIX filesystems, so two installers cannot both take it; a lock older
/// than the stale window is taken over (its owner died without cleanup).
pub(crate) const INSTALL_LOCK_DIR: &str = "$HOME/.dragent/remote/bin/install.lock";

/// How long a fresh lock may block another installer before giving up.
const LOCK_WAIT_SECONDS: u32 = 120;
/// A lock untouched this long belongs to a dead installer and is removed.
const LOCK_STALE_SECONDS: u32 = 600;
/// Free disk (KiB) the runtime install needs under `$HOME`.
const MIN_FREE_KIB: u32 = 256 * 1024;

/// Acquire the install lock. Sets `$lockdir`; the caller owns cleanup via
/// its EXIT trap (`rm -rf "$lockdir"`), which every caller here does.
pub(crate) fn install_lock_snippet() -> String {
    format!(
        r##"lockdir="{lock}"
mkdir -p "$HOME/.dragent/remote/bin"
lock_wait=0
while ! mkdir "$lockdir" 2>/dev/null; do
  now=$(date +%s 2>/dev/null || echo 0)
  mtime=$(stat -c %Y "$lockdir" 2>/dev/null || stat -f %m "$lockdir" 2>/dev/null || echo 0)
  if [ "$now" -gt 0 ] && [ "$mtime" -gt 0 ] && [ $((now - mtime)) -gt {stale} ]; then
    rm -rf "$lockdir"
    continue
  fi
  lock_wait=$((lock_wait + 1))
  if [ "$lock_wait" -gt {wait} ]; then
    echo 'Another Dragent install is already running on this machine. Wait for it to finish, then connect again.' >&2
    exit 1
  fi
  sleep 1
done
printf '%s\n' "$$" > "$lockdir/pid" 2>/dev/null || true
trap 'rm -rf "$lockdir"' EXIT
"##,
        lock = INSTALL_LOCK_DIR,
        stale = LOCK_STALE_SECONDS,
        wait = LOCK_WAIT_SECONDS,
    )
}

/// Clear, named preflight failures before anything is downloaded: a
/// writable home (and install folder) and room for the runtime.
pub(crate) fn preflight_snippet() -> String {
    format!(
        r##"if [ ! -w "$HOME" ]; then
  echo 'Dragent needs a writable home directory on this machine to install its workspace runtime.' >&2
  exit 1
fi
mkdir -p "$HOME/.dragent/remote/bin" 2>/dev/null || {{
  echo 'Dragent cannot create its install folder under $HOME on this machine.' >&2
  exit 1
}}
if [ ! -w "$HOME/.dragent/remote/bin" ]; then
  echo 'Dragent needs a writable install folder under $HOME on this machine.' >&2
  exit 1
fi
free_kb=$(df -Pk "$HOME" 2>/dev/null | awk 'NR==2 {{print $4}}')
case "$free_kb" in
  ''|*[!0-9]*)
    ;;
  *)
    if [ "$free_kb" -lt {min_free} ]; then
      echo "Dragent needs about 256 MB of free disk space under \$HOME to install its workspace runtime; only $((free_kb / 1024)) MB is free. Free some space, then connect again." >&2
      exit 1
    fi
    ;;
esac
"##,
        min_free = MIN_FREE_KIB,
    )
}

/// The glibc gate for Linux remotes (musl is unsupported), shared by the
/// download and upload paths. `$os` must already hold `linux`/`macos`.
pub(crate) fn glibc_snippet(min_glibc: &str) -> String {
    format!(
        r##"if [ "$os" = linux ]; then
  glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{{print $2}}')
  if [ -z "$glibc" ]; then
    echo 'Dragent needs a glibc-based Linux on this machine; musl distributions such as Alpine are not supported yet' >&2
    exit 1
  fi
  if ! awk -v have="$glibc" -v need={min_glibc} 'BEGIN {{ split(have, h, "."); split(need, n, "."); exit !(h[1] > n[1] || (h[1] == n[1] && h[2] >= n[2])) }}'; then
    echo "Dragent needs glibc {min_glibc} or newer on this machine, which has $glibc (for example Ubuntu 20.04, Debian 11 or RHEL 9 and later)" >&2
    exit 1
  fi
fi
"##
    )
}

/// The systemd user unit / launchd label for one runtime scope, e.g.
/// `dragent-host-v17-<orgkey>`. Scopes are `/<key>` or empty.
pub(crate) fn autostart_unit_name(protocol: u32, scope: &str) -> String {
    format!("dragent-host-v{}{}", protocol, scope.replace('/', "-"))
}

/// Enable (never start) user-level autostart so the runtime returns after
/// a server reboot without anyone connecting: a `systemctl --user` unit
/// with linger on Linux, a LaunchAgent on macOS. Starting now is left to
/// the provision script's own launch (which reuses a live daemon through
/// `--dragent-print-host-endpoint`, so there is never a second authority).
/// Every step is best-effort: where the user manager or linger is not
/// available without administrator rights, provisioning still succeeds and
/// the runtime simply starts on connect, as before. Rewriting the unit on
/// every provision keeps this idempotent; decommission removes it.
/// Expects `$binary`, `$DRAGENT_HOME`, `$DRAGENT_HOST_ENDPOINT_FILE` and
/// `$DRAGENT_HOST_LOG_FILE` to be set by the surrounding script.
pub(crate) fn autostart_snippet(protocol: u32, scope: &str) -> String {
    let unit = autostart_unit_name(protocol, scope);
    format!(
        r##"case "$(uname -s)" in
  Linux)
    if command -v systemctl >/dev/null 2>&1; then
      unit_dir="$HOME/.config/systemd/user"
      mkdir -p "$unit_dir" 2>/dev/null || true
      {{
        printf '[Unit]\nDescription=Dragent workspace runtime (protocol v{protocol})\nAfter=network.target\n\n'
        printf '[Service]\nType=simple\n'
        printf 'Environment=DRAGENT_HOME=%s\n' "$DRAGENT_HOME"
        printf 'Environment=DRAGENT_HOST_ENDPOINT_FILE=%s\n' "$DRAGENT_HOST_ENDPOINT_FILE"
        printf 'Environment=DRAGENT_HOST_LOG_FILE=%s\n' "$DRAGENT_HOST_LOG_FILE"
        printf 'ExecStart="%s" --dragent-print-host-endpoint\n' "$binary"
        printf '\n[Install]\nWantedBy=default.target\n'
      }} > "$unit_dir/{unit}.service" 2>/dev/null || true
      systemctl --user daemon-reload >/dev/null 2>&1 || true
      if command -v loginctl >/dev/null 2>&1; then
        loginctl enable-linger "$(id -un)" >/dev/null 2>&1 || true
      fi
      systemctl --user enable "{unit}.service" >/dev/null 2>&1 || true
    fi
    ;;
  Darwin)
    plist="$HOME/Library/LaunchAgents/com.{unit}.plist"
    mkdir -p "$HOME/Library/LaunchAgents" 2>/dev/null || true
    {{
      printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?>'
      printf '%s\n' '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
      printf '%s\n' '<plist version="1.0">'
      printf '<dict><key>Label</key><string>com.{unit}</string>'
      printf '<key>ProgramArguments</key><array><string>/bin/sh</string><string>-lc</string><string>exec %s --dragent-print-host-endpoint</string></array>' "$binary"
      printf '<key>EnvironmentVariables</key><dict>'
      printf '<key>DRAGENT_HOME</key><string>%s</string>' "$DRAGENT_HOME"
      printf '<key>DRAGENT_HOST_ENDPOINT_FILE</key><string>%s</string>' "$DRAGENT_HOST_ENDPOINT_FILE"
      printf '<key>DRAGENT_HOST_LOG_FILE</key><string>%s</string>' "$DRAGENT_HOST_LOG_FILE"
      printf '</dict><key>RunAtLoad</key><true/></dict></plist>\n'
    }} > "$plist" 2>/dev/null || true
    launchctl bootstrap "gui/$(id -u)" "$plist" >/dev/null 2>&1 || launchctl load -w "$plist" >/dev/null 2>&1 || true
    ;;
esac
"##
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn parses(script: &str) {
        let status = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(script)
            .status()
            .unwrap();
        assert!(status.success(), "script does not parse:\n{script}");
    }

    #[test]
    fn snippets_parse_as_shell() {
        parses(&install_lock_snippet());
        parses(&preflight_snippet());
        parses(&glibc_snippet("2.31"));
        parses(&autostart_snippet(17, ""));
        parses(&autostart_snippet(17, "/org-key"));
    }

    #[test]
    fn lock_fences_concurrent_installs_and_takes_over_stale_locks() {
        let lock = install_lock_snippet();
        assert!(lock.contains("while ! mkdir \"$lockdir\""));
        assert!(lock.contains("install.lock"));
        assert!(lock.contains("-gt 600"), "{lock}");
        assert!(
            lock.contains("Another Dragent install is already running"),
            "{lock}"
        );
        assert!(lock.contains("rm -rf \"$lockdir\""), "{lock}");
    }

    #[test]
    fn preflight_names_disk_and_home_failures() {
        let preflight = preflight_snippet();
        assert!(preflight.contains("writable home directory"), "{preflight}");
        assert!(preflight.contains("free disk space"), "{preflight}");
        assert!(preflight.contains("df -Pk"), "{preflight}");
    }

    #[test]
    fn autostart_enables_both_managers_without_starting_now() {
        let script = autostart_snippet(17, "/org-key");
        assert!(script.contains("systemctl --user enable"), "{script}");
        assert!(script.contains("loginctl enable-linger"), "{script}");
        assert!(script.contains("launchctl bootstrap"), "{script}");
        assert!(
            script.contains("dragent-host-v17-org-key.service"),
            "{script}"
        );
        assert!(
            script.contains("com.dragent-host-v17-org-key.plist"),
            "{script}"
        );
        // Enable-only on Linux: the provision launch owns the first start.
        assert!(!script.contains("enable --now"), "{script}");
        assert_eq!(autostart_unit_name(17, ""), "dragent-host-v17");
        assert_eq!(autostart_unit_name(17, "/abc"), "dragent-host-v17-abc");
    }

    #[test]
    fn a_held_lock_blocks_until_released() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("dragent-lock-{}", std::process::id()));
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".dragent/remote/bin/install.lock")).unwrap();
        let lock = install_lock_snippet();
        // Shorten the wait so the test stays fast.
        let lock = lock.replace("-gt 120", "-gt 2");
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&lock)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("already running"),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Releasing the lock lets the next installer in, and its EXIT trap
        // cleans up after itself.
        std::fs::remove_dir_all(home.join(".dragent/remote/bin/install.lock")).unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&lock)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!home.join(".dragent/remote/bin/install.lock").exists());
        let _ = std::fs::set_permissions(root.join("home"), std::fs::Permissions::from_mode(0o755));
        std::fs::remove_dir_all(root).unwrap();
    }
}
