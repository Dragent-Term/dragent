//! A program run in a terminal nobody sees. Some programs, such as an
//! agent's sign-in, only talk to a terminal: this gives them one, passes on
//! what they print, and takes what the person answers elsewhere.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{mpsc, Mutex, PoisonError};

use anyhow::{Context, Result};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};

/// Wide, so that a long link stays in one piece.
const COLUMNS: u16 = 2000;

#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Output(String),
    /// It ended, well or not. A last output may still follow.
    Ended(bool),
}

/// The running program: dropping this stops it.
pub struct Quiet {
    input: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    _terminal: Mutex<Box<dyn MasterPty + Send>>,
}

impl Quiet {
    /// Type `text` into it.
    pub fn write(&self, text: &str) -> std::io::Result<()> {
        let mut input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        input.write_all(text.as_bytes())?;
        input.flush()
    }

    pub fn stop(&self) {
        let _ = self.killer.lock().unwrap_or_else(PoisonError::into_inner).kill();
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start `words` (a program and its arguments) in `folder`.
pub fn run_quietly(
    words: &[OsString],
    env: &[(OsString, OsString)],
    folder: &Path,
) -> Result<(Quiet, mpsc::Receiver<Said>)> {
    let size = PtySize { rows: 50, cols: COLUMNS, pixel_width: 0, pixel_height: 0 };
    let pair = native_pty_system().openpty(size).context("no terminal to run it in")?;
    let mut command = CommandBuilder::from_argv(words.to_vec());
    command.env("TERM", "xterm-256color");
    for (key, value) in env {
        command.env(key, value);
    }
    command.cwd(dunce::simplified(folder));
    let mut child = pair.slave.spawn_command(command).context("it couldn't be started")?;
    drop(pair.slave);
    let killer = child.clone_killer();
    let mut output = pair.master.try_clone_reader()?;
    let input = pair.master.take_writer()?;
    let (tell, heard) = mpsc::channel();
    let ended = tell.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(count @ 1..) = output.read(&mut chunk) {
            let text = String::from_utf8_lossy(&chunk[..count]).into_owned();
            if tell.send(Said::Output(text)).is_err() {
                return;
            }
        }
    });
    std::thread::spawn(move || {
        let well = child.wait().is_ok_and(|status| status.success());
        let _ = ended.send(Said::Ended(well));
    });
    let quiet = Quiet { input: Mutex::new(input), killer: Mutex::new(killer), _terminal: Mutex::new(pair.master) };
    Ok((quiet, heard))
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use super::*;

    fn sh(script: &str) -> Vec<OsString> {
        ["sh", "-c", script].map(OsString::from).to_vec()
    }

    /// All it prints until it ends, and whether it ended well.
    fn until_end(heard: &mpsc::Receiver<Said>) -> (String, Option<bool>) {
        let (mut text, mut well) = (String::new(), None);
        while let Ok(said) = heard.recv_timeout(Duration::from_secs(if well.is_some() { 1 } else { 10 })) {
            match said {
                Said::Output(more) => text.push_str(&more),
                Said::Ended(how) => well = Some(how),
            }
        }
        (text, well)
    }

    #[test]
    fn it_has_a_terminal_and_takes_an_answer() {
        let script = "test -t 0 && test -t 1 || exit 3; printf 'Code: '; read code; echo \"got $code\"";
        let (quiet, heard) = run_quietly(&sh(script), &[], Path::new("/")).unwrap();
        quiet.write("abc\r").unwrap();
        let (text, well) = until_end(&heard);
        assert!(text.contains("got abc"), "{text:?}");
        assert_eq!(well, Some(true));
    }

    #[test]
    fn a_long_link_stays_in_one_piece() {
        let link = format!("https://example.com/{}", "a".repeat(900));
        let (_quiet, heard) = run_quietly(&sh(&format!("echo {link}")), &[], Path::new("/")).unwrap();
        assert!(until_end(&heard).0.contains(&link));
    }

    #[test]
    fn dropping_it_stops_the_program() {
        let (quiet, heard) = run_quietly(&sh("sleep 30"), &[], Path::new("/")).unwrap();
        drop(quiet);
        assert_eq!(until_end(&heard).1, Some(false));
    }
}
