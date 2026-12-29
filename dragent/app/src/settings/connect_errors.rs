//! Turning raw SSH and install errors into a clear title plus a next step.
//!
//! Raw OpenSSH stderr ("Permission denied (publickey,password).") tells a
//! person neither what went wrong nor what to do next. [`describe`] classifies
//! it; callers show [`ConnectError::display`] and keep the raw text available
//! behind their existing log toggle. Authentication and host-key failures are
//! permanent (retrying the same way fails the same way); network failures are
//! worth retrying — see [`ConnectErrorKind::retryable`].

/// What kind of connection failure a raw error describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectErrorKind {
    PermissionDenied,
    HostKeyChanged,
    HostKeyUnknown,
    ConnectionRefused,
    TimedOut,
    DnsFailure,
    Unreachable,
    TooManyAuthFailures,
    BadKey,
    RuntimeInstall,
    Other,
}

impl ConnectErrorKind {
    /// Whether retrying the connection could succeed on its own. Sign-in,
    /// host-key and install failures need a change first, so they never
    /// retry; network-shaped failures (refused while a machine boots, a
    /// dropped route, DNS while a VPN comes up) do.
    pub fn retryable(self) -> bool {
        !matches!(
            self,
            Self::PermissionDenied
                | Self::HostKeyChanged
                | Self::HostKeyUnknown
                | Self::TooManyAuthFailures
                | Self::BadKey
                | Self::RuntimeInstall
        )
    }
}

/// A classified connection failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectError {
    pub kind: ConnectErrorKind,
    /// One sentence naming the problem.
    pub title: String,
    /// One sentence saying what to do next.
    pub next_step: String,
}

impl ConnectError {
    /// Title and next step as one line, for the existing error rows.
    pub fn display(&self) -> String {
        format!("{} {}", self.title, self.next_step)
    }

    pub fn retryable(&self) -> bool {
        self.kind.retryable()
    }
}

/// Classify raw SSH / provisioning output. `username` is the account the
/// attempt used when known (named in the sign-in guidance); `host_label` is
/// the saved destination for the host-key remedy.
pub fn describe(raw: &str, username: Option<&str>, host_label: Option<&str>) -> ConnectError {
    let lower = raw.to_lowercase();
    let has = |needle: &str| lower.contains(needle);

    // Host keys first: a changed key is security-relevant and must never be
    // retried or softened into a generic failure.
    if has("host identification has changed")
        || has("isn't the one you trusted")
        || has("isnt the one you trusted")
        || (has("offending") && has("key"))
    {
        let target = host_label.unwrap_or("<host>");
        return ConnectError {
            kind: ConnectErrorKind::HostKeyChanged,
            title: crate::i18n::translate("settings.connect_errors.the-machine-s-host-key-has-changed", "The machine's host key has changed.").into(),
            next_step: crate::i18n::translate_fmt("settings.connect_errors.that-happens-after-a-reinstall-but-it-can-also-m", "That happens after a reinstall, but it can also mean someone is intercepting \
                 the connection. If you expected it, remove the old key with \
                 `ssh-keygen -R {target}`, then connect again.", &[("target", target)]),
        };
    }
    if has("too many authentication failures") {
        return ConnectError {
            kind: ConnectErrorKind::TooManyAuthFailures,
            title: crate::i18n::translate("settings.connect_errors.too-many-sign-in-attempts-failed", "Too many sign-in attempts failed.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-machine-stopped-accepting-sign-ins-after-too", "The machine stopped accepting sign-ins after too many tries. Use a \
                        fixed identity list (IdentitiesOnly yes in your SSH config, or pick \
                        one specific key for this machine) so only that key is offered.")
                .into(),
        };
    }
    // A key that can't be read (passphrase, format, permissions) before the
    // generic sign-in refusal it usually ends in.
    if has("bad passphrase")
        || has("enter passphrase")
        || has("load key")
        || has("are too open")
        || has("bad permissions")
        || has("unprotected private key")
        || has("invalid format")
    {
        return ConnectError {
            kind: ConnectErrorKind::BadKey,
            title: crate::i18n::translate("settings.connect_errors.your-key-couldn-t-be-used", "Your key couldn't be used.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-saved-key-may-need-a-passphrase-be-in-the-wr", "The saved key may need a passphrase, be in the wrong format, or have \
                        open permissions. Re-enter the key or its passphrase in this machine's \
                        settings.")
                .into(),
        };
    }
    if has("permission denied") {
        let next_step = match username.filter(|user| !user.is_empty()) {
            Some(user) => crate::i18n::translate_fmt("settings.connect_errors.check-the-username-this-attempt-used-user-and-th", "Check the username — this attempt used “{user}” — and that the password or \
                 key matches that account. If sign-in keeps failing, the machine may use a \
                 different account or key than the one saved here.", &[("user", user)]),
            None => crate::i18n::translate("settings.connect_errors.check-the-username-and-that-the-password-or-key", "Check the username, and that the password or key matches that account. \
                     If sign-in keeps failing, the machine may use a different account or key \
                     than the one saved here.")
                .into(),
        };
        return ConnectError {
            kind: ConnectErrorKind::PermissionDenied,
            title: crate::i18n::translate("settings.connect_errors.the-machine-refused-the-sign-in", "The machine refused the sign-in.").into(),
            next_step,
        };
    }
    if has("host key verification failed") || has("no such host key") || has("authenticity of host")
    {
        return ConnectError {
            kind: ConnectErrorKind::HostKeyUnknown,
            title: crate::i18n::translate("settings.connect_errors.this-machine-s-host-key-isn-t-trusted-yet", "This machine's host key isn't trusted yet.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.compare-the-fingerprint-on-this-machine-s-page-a", "Compare the fingerprint on this machine's page and trust it before \
                        connecting.")
                .into(),
        };
    }
    if has("connection refused") {
        return ConnectError {
            kind: ConnectErrorKind::ConnectionRefused,
            title: crate::i18n::translate("settings.connect_errors.the-connection-was-refused", "The connection was refused.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.nothing-accepted-the-connection-on-that-port-che", "Nothing accepted the connection on that port. Check that SSH is \
                        running on the machine (sshd) and that the port is correct, then try \
                        again.")
                .into(),
        };
    }
    if has("could not resolve hostname")
        || has("name or service not known")
        || has("name resolution")
        || has("nodename nor servname")
    {
        return ConnectError {
            kind: ConnectErrorKind::DnsFailure,
            title: crate::i18n::translate("settings.connect_errors.that-hostname-couldn-t-be-resolved", "That hostname couldn't be resolved.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.check-for-a-typo-in-the-address-and-that-you-re", "Check for a typo in the address and that you're connected to the \
                        network or VPN that can resolve it, then try again.")
                .into(),
        };
    }
    if has("connection timed out")
        || has("operation timed out")
        || has("timed out during banner exchange")
        || has("connection establishment")
    {
        return ConnectError {
            kind: ConnectErrorKind::TimedOut,
            title: crate::i18n::translate("settings.connect_errors.the-connection-timed-out", "The connection timed out.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-machine-didn-t-answer-in-time-check-that-the", "The machine didn't answer in time. Check that the firewall or security \
                        group allows this port, that any VPN is connected, and that the \
                        machine's address hasn't changed.")
                .into(),
        };
    }
    if has("network is unreachable")
        || has("no route to host")
        || has("host is unreachable")
        || has("unreachable")
    {
        return ConnectError {
            kind: ConnectErrorKind::Unreachable,
            title: crate::i18n::translate("settings.connect_errors.the-machine-couldn-t-be-reached", "The machine couldn't be reached.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.your-network-has-no-route-to-it-check-any-vpn-co", "Your network has no route to it. Check any VPN connection and firewall \
                        rules, and that the machine's address hasn't changed.")
                .into(),
        };
    }
    // Runtime provisioning runs on the machine; its errors arrive prefixed
    // with the SSH label but name the install problem themselves.
    if has("glibc") || has("musl") {
        return ConnectError {
            kind: ConnectErrorKind::RuntimeInstall,
            title: crate::i18n::translate("settings.connect_errors.the-workspace-runtime-couldn-t-be-installed-on-t", "The workspace runtime couldn't be installed on the machine.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-machine-s-system-libraries-are-too-old-for-t", "The machine's system libraries are too old for the runtime (it needs \
                        glibc 2.31 or newer; musl-based systems aren't supported). Use a newer \
                        machine, or install a compatible runtime there yourself.")
                .into(),
        };
    }
    if has("curl or wget") || has("neither curl nor wget") || has("needs curl") {
        return ConnectError {
            kind: ConnectErrorKind::RuntimeInstall,
            title: crate::i18n::translate("settings.connect_errors.the-workspace-runtime-couldn-t-be-installed-on-t", "The workspace runtime couldn't be installed on the machine.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-install-downloads-the-runtime-with-curl-or-w", "The install downloads the runtime with curl or wget, and neither was \
                        found on the machine. Install one there, then try again.")
                .into(),
        };
    }
    if has("no space left") || has("disk quota") {
        return ConnectError {
            kind: ConnectErrorKind::RuntimeInstall,
            title: crate::i18n::translate("settings.connect_errors.the-workspace-runtime-couldn-t-be-installed-on-t", "The workspace runtime couldn't be installed on the machine.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-machine-ran-out-of-disk-space-during-the-ins", "The machine ran out of disk space during the install. Free space \
                        there, then try again.")
                .into(),
        };
    }
    if has("checksum") || has("sha256") || has("failed to download") || has("couldn't download") {
        return ConnectError {
            kind: ConnectErrorKind::RuntimeInstall,
            title: crate::i18n::translate("settings.connect_errors.the-workspace-runtime-couldn-t-be-installed-on-t", "The workspace runtime couldn't be installed on the machine.").into(),
            next_step: crate::i18n::translate("settings.connect_errors.the-download-didn-t-complete-or-didn-t-match-its", "The download didn't complete or didn't match its checksum. Check the \
                        machine's internet connection, then try again.")
                .into(),
        };
    }
    ConnectError {
        kind: ConnectErrorKind::Other,
        title: crate::i18n::translate("settings.connect_errors.couldn-t-connect-to-the-machine", "Couldn't connect to the machine.").into(),
        next_step: crate::i18n::translate("settings.connect_errors.check-the-address-port-and-network-connection-th", "Check the address, port and network connection, then try again. The full \
                    log has the details.")
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_denied_names_the_username_and_never_retries() {
        let error = describe(
            "ubuntu@HOST: Permission denied (publickey,password).",
            Some("ubuntu"),
            None,
        );
        assert_eq!(error.kind, ConnectErrorKind::PermissionDenied);
        assert!(!error.retryable());
        assert!(error.title.contains("refused"), "{}", error.title);
        assert!(error.next_step.contains("ubuntu"), "{}", error.next_step);
        assert!(error.display().contains("refused"));
    }

    #[test]
    fn permission_denied_without_a_username_stays_generic() {
        let error = describe("Permission denied (publickey).", None, None);
        assert_eq!(error.kind, ConnectErrorKind::PermissionDenied);
        assert!(error.next_step.contains("username"), "{}", error.next_step);
    }

    #[test]
    fn changed_host_key_names_the_remedy_target() {
        let error = describe(
            "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n\
             Host key verification failed.",
            None,
            Some("[HOST]:2222"),
        );
        assert_eq!(error.kind, ConnectErrorKind::HostKeyChanged);
        assert!(!error.retryable());
        assert!(
            error.next_step.contains("ssh-keygen -R [HOST]:2222"),
            "{}",
            error.next_step
        );
        // The saved-machine message from the reachability probe classifies too.
        let saved = describe(
            "The machine's host key isn't the one you trusted before.",
            None,
            Some("HOST"),
        );
        assert_eq!(saved.kind, ConnectErrorKind::HostKeyChanged);
    }

    #[test]
    fn unknown_host_key_is_permanent() {
        let error = describe("Host key verification failed.", None, None);
        assert_eq!(error.kind, ConnectErrorKind::HostKeyUnknown);
        assert!(!error.retryable());
        assert!(
            error.next_step.contains("fingerprint"),
            "{}",
            error.next_step
        );
    }

    #[test]
    fn too_many_auth_failures_suggests_identities_only() {
        let error = describe(
            "Too many authentication failures for ubuntu",
            Some("ubuntu"),
            None,
        );
        assert_eq!(error.kind, ConnectErrorKind::TooManyAuthFailures);
        assert!(!error.retryable());
        assert!(
            error.next_step.contains("IdentitiesOnly"),
            "{}",
            error.next_step
        );
    }

    #[test]
    fn bad_key_cases_are_permanent_and_checked_before_permission_denied() {
        for raw in [
            "Load key \"id_ed25519\": bad passphrase",
            "Enter passphrase for key '/home/dev/.ssh/id_rsa':",
            "Permissions 0644 for 'id_rsa' are too open.",
        ] {
            let error = describe(raw, None, None);
            assert_eq!(error.kind, ConnectErrorKind::BadKey, "{raw}");
            assert!(!error.retryable(), "{raw}");
        }
    }

    #[test]
    fn refused_names_sshd_and_port_and_retries() {
        let error = describe(
            "ssh: connect to host HOST port 22: Connection refused",
            None,
            None,
        );
        assert_eq!(error.kind, ConnectErrorKind::ConnectionRefused);
        assert!(error.retryable());
        assert!(error.next_step.contains("sshd"), "{}", error.next_step);
        assert!(error.next_step.contains("port"), "{}", error.next_step);
    }

    #[test]
    fn timeout_and_unreachable_name_firewall_vpn_and_address() {
        let timed_out = describe(
            "ssh: connect to host HOST port 22: Connection timed out",
            None,
            None,
        );
        assert_eq!(timed_out.kind, ConnectErrorKind::TimedOut);
        assert!(timed_out.retryable());
        assert!(
            timed_out.next_step.contains("firewall"),
            "{}",
            timed_out.next_step
        );
        let unreachable = describe(
            "ssh: connect to host HOST port 22: No route to host",
            None,
            None,
        );
        assert_eq!(unreachable.kind, ConnectErrorKind::Unreachable);
        assert!(unreachable.retryable());
        let unreachable2 = describe("connect: Network is unreachable", None, None);
        assert_eq!(unreachable2.kind, ConnectErrorKind::Unreachable);
    }

    #[test]
    fn dns_failure_retries() {
        for raw in [
            "ssh: Could not resolve hostname HOST: Name or service not known",
            "Temporary failure in name resolution",
        ] {
            let error = describe(raw, None, None);
            assert_eq!(error.kind, ConnectErrorKind::DnsFailure, "{raw}");
            assert!(error.retryable(), "{raw}");
        }
    }

    #[test]
    fn runtime_install_failures_are_named_and_permanent() {
        let glibc = describe(
            "SSH install: Dragent needs glibc 2.31 or newer on this machine, which has 2.28",
            None,
            None,
        );
        assert_eq!(glibc.kind, ConnectErrorKind::RuntimeInstall);
        assert!(!glibc.retryable());
        assert!(
            glibc.next_step.contains("glibc 2.31"),
            "{}",
            glibc.next_step
        );
        let musl = describe(
            "Dragent needs a glibc-based Linux on this machine; musl distributions such as Alpine are not supported yet",
            None,
            None,
        );
        assert_eq!(musl.kind, ConnectErrorKind::RuntimeInstall);
        let curl = describe(
            "Dragent needs curl or wget on this machine to install its workspace runtime",
            None,
            None,
        );
        assert_eq!(curl.kind, ConnectErrorKind::RuntimeInstall);
        assert!(
            curl.next_step.contains("curl or wget"),
            "{}",
            curl.next_step
        );
        let disk = describe("cp: write error: No space left on device", None, None);
        assert_eq!(disk.kind, ConnectErrorKind::RuntimeInstall);
        assert!(disk.next_step.contains("disk space"), "{}", disk.next_step);
        let checksum = describe(
            "sha256sum: WARNING: 1 computed checksum did NOT match",
            None,
            None,
        );
        assert_eq!(checksum.kind, ConnectErrorKind::RuntimeInstall);
    }

    #[test]
    fn unknown_errors_get_a_generic_retryable_message() {
        let error = describe(
            "kex_exchange_identification: Connection closed by remote host",
            None,
            None,
        );
        assert_eq!(error.kind, ConnectErrorKind::Other);
        assert!(error.retryable());
        assert!(!error.title.is_empty() && !error.next_step.is_empty());
    }
}
