//! A read-only command whose output the desktop follows for as long as it
//! wants (an agent's conversation, see `crate::remote_transcript`). It has a
//! compressed SSH connection of its own, so however much it sends, the one
//! terminals and health checks use isn't queued behind it. It ends on the
//! machine when the desktop lets go of it.
use super::{quote, RemoteConnection, SshCommand};
use std::process::{Child, ChildStdout, Stdio};

pub(crate) struct Followed {
    child: Child,
    // SSH may ask for its credential until it is signed in.
    _ssh: SshCommand,
}

impl Followed {
    pub(crate) fn stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl RemoteConnection {
    /// Run `script` on the machine. Refused while the machine is
    /// disconnected; never reconnects it.
    pub(crate) fn follow(&self, script: &str) -> Result<Followed, String> {
        if self.is_suspended() {
            return Err("the machine is disconnected".into());
        }
        if self.host.credential_account()? != self.credential_binding {
            return Err("SSH destination or key changed".into());
        }
        let mut command = self.host.command_with_secret(self.secret.as_ref())?;
        command
            .args([
                "-C",
                "-T",
                "-o",
                "ControlMaster=no",
                "-o",
                "ControlPath=none",
            ])
            .arg("--")
            .arg(&self.host.host)
            .arg(format!("sh -c {}", quote(script)))
            // Held open: the script ends when this side closes it.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let child = command.spawn().map_err(|e| e.to_string())?;
        Ok(Followed {
            child,
            _ssh: command,
        })
    }
}
