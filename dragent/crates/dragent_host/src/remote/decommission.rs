//! Remote decommission: stop the workspace runtime, remove its autostart
//! and delete Dragent's remote data directory (`$HOME/.dragent/remote`:
//! binaries, runtime state, install locks). Project files elsewhere on
//! the machine are never touched. Best-effort per step — a runtime that
//! is already stopped, or a host without systemd/launchd, still clears.
use super::{Secret, SshHost};

pub(crate) fn decommission_script() -> &'static str {
    r##"set -u
# Stop every runtime version/scope by the pid its endpoint recorded.
for endpoint in "$HOME"/.dragent/remote/runtime-v*/host-v1.json "$HOME"/.dragent/remote/runtime-v*/*/host-v1.json; do
  [ -f "$endpoint" ] || continue
  pid=$(sed -n 's/.*"pid"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$endpoint" | head -n 1)
  case "$pid" in
    ''|*[!0-9]*) ;;
    *) kill "$pid" 2>/dev/null || true ;;
  esac
done
sleep 1
pkill -f "$HOME/.dragent/remote/bin/v[0-9]*/dragent-host" 2>/dev/null || true
# Remove user-level autostart (units/plists the provision script enabled).
if command -v systemctl >/dev/null 2>&1; then
  for unit in "$HOME"/.config/systemd/user/dragent-host-v*.service; do
    [ -e "$unit" ] || continue
    systemctl --user disable --now "$(basename "$unit")" >/dev/null 2>&1 || true
    rm -f "$unit"
  done
  systemctl --user daemon-reload >/dev/null 2>&1 || true
fi
if [ -d "$HOME/Library/LaunchAgents" ]; then
  for plist in "$HOME"/Library/LaunchAgents/com.dragent-host-v*.plist; do
    [ -e "$plist" ] || continue
    launchctl bootout "gui/$(id -u)/$(basename "$plist" .plist)" >/dev/null 2>&1 || true
    launchctl unload -w "$plist" >/dev/null 2>&1 || true
    rm -f "$plist"
  done
fi
rm -rf "$HOME/.dragent/remote"
"##
}

impl SshHost {
    /// Remove Dragent from this machine (see module docs). Uses the saved
    /// credential, like [`SshHost::test`], so it works while disconnected.
    pub fn decommission(&self) -> Result<(), String> {
        let secret = self
            .credential_account()
            .ok()
            .and_then(|account| {
                crate::secrets::get(dragent_paths::remote_keychain_service(), &account)
                    .ok()
                    .flatten()
            })
            .map(Secret);
        self.exec(decommission_script(), secret.as_ref())?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn decommission_script_stops_removes_autostart_and_deletes_only_dragent_data() {
        let script = decommission_script();
        for needle in [
            "runtime-v*/host-v1.json",
            "systemctl --user disable --now",
            "launchctl bootout",
            "rm -rf \"$HOME/.dragent/remote\"",
        ] {
            assert!(script.contains(needle), "missing {needle}:\n{script}");
        }
        let status = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(script)
            .status()
            .unwrap();
        assert!(status.success(), "decommission script does not parse");
    }

    #[test]
    fn decommission_keeps_project_files_and_clears_the_remote_dir() {
        let root = std::env::temp_dir().join(format!("dragent-decom-{}", std::process::id()));
        let home = root.join("home");
        let project = home.join("work/app");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("keep.txt"), b"mine").unwrap();
        let remote = home.join(".dragent/remote/bin/v17");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::write(remote.join("dragent-host"), b"bin").unwrap();
        std::fs::create_dir_all(home.join(".dragent/remote/runtime-v17")).unwrap();
        std::fs::write(
            home.join(".dragent/remote/runtime-v17/host-v1.json"),
            br#"{"pid":999999}"#,
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".config/systemd/user")).unwrap();
        std::fs::write(
            home.join(".config/systemd/user/dragent-host-v17.service"),
            b"[Unit]\n",
        )
        .unwrap();
        // A stand-in systemctl, so the unit-removal path runs anywhere.
        let fake_bin = root.join("bin");
        std::fs::create_dir_all(&fake_bin).unwrap();
        let fake = fake_bin.join("systemctl");
        std::fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", fake_bin.display(), std::env::var("PATH").unwrap());
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(decommission_script())
            .env("HOME", &home)
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!home.join(".dragent/remote").exists());
        assert!(!home
            .join(".config/systemd/user/dragent-host-v17.service")
            .exists());
        assert_eq!(std::fs::read(project.join("keep.txt")).unwrap(), b"mine");
        std::fs::remove_dir_all(root).unwrap();
    }
}
