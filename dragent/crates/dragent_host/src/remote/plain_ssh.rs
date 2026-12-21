//! The plain-SSH escape hatch: the same OpenSSH destination, options and
//! authentication as every other connection to the machine, but run
//! interactively in a local terminal (`ssh -t …`) with no workspace
//! runtime involved. Offered when the runtime cannot be installed or
//! started, so the machine is still reachable by hand.
use super::{quote, HostKeys, SshHost};

impl SshHost {
    /// One shell line for a local terminal: `ssh -t` with this host's
    /// options (config file, port, user, key, jump host, proxy command,
    /// identity agent, agent forwarding) and destination. `BatchMode` is
    /// dropped — an interactive terminal must be able to prompt.
    pub fn plain_ssh_command_line(&self) -> Result<String, String> {
        let command = self.ssh_command(None, HostKeys::Strict)?;
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let mut line = String::from("ssh -t");
        let mut index = 0;
        while index < args.len() {
            if args[index] == "-o" && args.get(index + 1).is_some_and(|v| v == "BatchMode=yes") {
                index += 2;
                continue;
            }
            line.push(' ');
            line.push_str(&quote(&args[index]));
            index += 1;
        }
        line.push_str(" -- ");
        line.push_str(&quote(&self.host));
        Ok(line)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Authentication, SshHost};
    use std::path::PathBuf;

    fn host() -> SshHost {
        SshHost {
            host: "build.example".into(),
            name: String::new(),
            proxy_jump: Some("bastion.example".into()),
            user: Some("dev".into()),
            port: Some(2222),
            identity_file: Some(PathBuf::from("/keys/id_ed25519")),
            config_file: None,
            forward_agent: false,
            authentication: Authentication::Agent,
            proxy_command: Some("nc -X 5 -x proxy.example:1080 %h %p".into()),
            identity_agent: Some("/tmp/agent.sock".into()),
        }
    }

    #[test]
    fn plain_ssh_reuses_the_saved_destination_interactively() {
        let line = host().plain_ssh_command_line().unwrap();
        assert!(line.starts_with("ssh -t"), "{line}");
        assert!(line.ends_with("'build.example'"), "{line}");
        assert!(!line.contains("BatchMode"), "{line}");
        for needle in [
            "ProxyCommand=nc -X 5 -x proxy.example:1080 %h %p",
            "IdentityAgent=/tmp/agent.sock",
            "StrictHostKeyChecking=yes",
            "'2222'",
            "'dev'",
            "bastion.example",
            "/keys/id_ed25519",
        ] {
            assert!(line.contains(needle), "missing {needle}:\n{line}");
        }
    }

    #[test]
    fn proxy_and_agent_validation() {
        let mut host = host();
        // Spaces and %h/%p tokens are the whole point of a proxy command.
        assert_eq!(host.validate(), Ok(()));
        host.proxy_command = Some("nc %h %p\nrm -rf /".into());
        assert_eq!(host.validate(), Err("Invalid proxy command".into()));
        host.proxy_command = Some("   ".into());
        assert_eq!(host.validate(), Err("Invalid proxy command".into()));
        host.proxy_command = None;
        host.identity_agent = Some("/tmp/a.sock\r\nProxyCommand=x".into());
        assert_eq!(host.validate(), Err("Invalid identity agent".into()));
    }

    #[test]
    fn saved_hosts_without_the_new_fields_still_load() {
        // A machine saved before proxy_command/identity_agent existed.
        let saved = r#"{"host":"build.example","name":"","proxy_jump":null,"user":"dev","port":2222,"identity_file":null,"forward_agent":false,"authentication":"Agent"}"#;
        let host: SshHost = serde_json::from_str(saved).unwrap();
        assert_eq!(host.proxy_command, None);
        assert_eq!(host.identity_agent, None);
    }
}
