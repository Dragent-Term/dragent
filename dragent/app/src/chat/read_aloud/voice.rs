//! The computer's own voice, on each system.

use std::sync::Arc;
use std::time::Duration;

/// Called with the word being said: where it starts and how long it is, in
/// UTF-16 units of the text.
pub(super) type Word = Arc<dyn Fn(usize, usize) + Send + Sync>;

/// How often a voice looks whether it should still be reading.
const LOOK: Duration = Duration::from_millis(50);

/// Say `text`, `speed` times as fast as the person has their voice, until its
/// end or until `going` says no. Blocks. `Err` when there is no voice.
#[cfg(target_os = "macos")]
pub(super) fn speak(
    text: &str,
    speed: f32,
    going: &dyn Fn() -> bool,
    word: Word,
) -> Result<(), ()> {
    mac::speak(text, speed, going, word)
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
mod mac {
    //! The voice chosen in System Settings, which only this older interface
    //! speaks with. It runs on the thread that made it and tells of its words
    //! on the main one.

    use std::sync::atomic::{AtomicBool, Ordering};

    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{NSObject, NSObjectProtocol};
    use objc2::{define_class, msg_send, AnyThread, DefinedClass};
    use objc2_app_kit::NSSpeechSynthesizer;
    use objc2_foundation::{NSRange, NSString};

    use super::*;

    struct Hears {
        word: Word,
        ended: Arc<AtomicBool>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[ivars = Hears]
        struct Listener;

        unsafe impl NSObjectProtocol for Listener {}

        // What the synthesizer's delegate is asked for. The bindings would
        // have it live on the main thread; the system doesn't mind.
        impl Listener {
            #[unsafe(method(speechSynthesizer:didFinishSpeaking:))]
            fn ended(&self, _: &NSSpeechSynthesizer, _: bool) {
                self.ivars().ended.store(true, Ordering::Release);
            }

            #[unsafe(method(speechSynthesizer:willSpeakWord:ofString:))]
            fn says(&self, _: &NSSpeechSynthesizer, range: NSRange, _: &NSString) {
                (self.ivars().word)(range.location, range.length);
            }
        }
    );

    impl Listener {
        fn new(hears: Hears) -> Retained<Self> {
            let this = Self::alloc().set_ivars(hears);
            unsafe { msg_send![super(this), init] }
        }
    }

    pub fn speak(text: &str, speed: f32, going: &dyn Fn() -> bool, word: Word) -> Result<(), ()> {
        autoreleasepool(|_| {
            let voice =
                NSSpeechSynthesizer::initWithVoice(NSSpeechSynthesizer::alloc(), None).ok_or(())?;
            let ended = Arc::new(AtomicBool::new(false));
            let listener = Listener::new(Hears {
                word,
                ended: ended.clone(),
            });
            let _: () = unsafe { msg_send![&voice, setDelegate: &*listener] };
            voice.setRate(voice.rate() * speed);
            // Stopped while the voice was being found.
            if !going() {
                return Ok(());
            }
            if !voice.startSpeakingString(&NSString::from_str(text)) {
                return Err(());
            }
            while going() && !ended.load(Ordering::Acquire) {
                std::thread::sleep(LOOK);
            }
            voice.setDelegate(None);
            voice.stopSpeaking();
            // The main thread may be telling the listener a word right now.
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        })
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn speak(
    text: &str,
    speed: f32,
    going: &dyn Fn() -> bool,
    word: Word,
) -> Result<(), ()> {
    use std::io::Write as _;
    use std::process::Stdio;

    use crate::process_ext::NoWindow as _;

    let mut voice = command(speed)
        .stdin(Stdio::piped())
        .stdout(if cfg!(windows) {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .no_window()
        .spawn()
        .map_err(|_| ())?;
    if let Some(mut input) = voice.stdin.take() {
        let text = text.to_string();
        // It may read as it goes, so writing must not hold up starting.
        crate::bg::detach(move || {
            let _ = input.write_all(text.as_bytes());
        });
    }
    let mut guess = Guess::new(text, speed);
    if let Some(output) = voice.stdout.take() {
        let word = word.clone();
        crate::bg::detach(move || {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(output)
                .lines()
                .map_while(Result::ok)
            {
                if let Some((at, len)) = told(&line) {
                    word(at, len);
                }
            }
        });
    }
    while going() {
        match voice.try_wait() {
            Ok(None) => {}
            Ok(Some(ended)) if ended.success() => return Ok(()),
            _ => return Err(()),
        }
        if cfg!(not(windows)) {
            if let Some((at, len)) = guess.now() {
                word(at, len);
            }
        }
        std::thread::sleep(LOOK);
    }
    let _ = voice.kill();
    let _ = voice.wait();
    Ok(())
}

/// The program that reads what it is given.
#[cfg(windows)]
fn command(speed: f32) -> std::process::Command {
    // Its rate goes from -10 to 10, three times as fast at 10.
    let rate = (speed.ln() / 3f32.ln() * 10.0).round() as i32;
    let script = format!(
        "[Console]::InputEncoding = [Text.Encoding]::UTF8; \
         $text = [Console]::In.ReadToEnd(); \
         Add-Type -AssemblyName System.Speech; \
         $voice = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $voice.Rate = {rate}; \
         $null = Register-ObjectEvent $voice SpeakProgress -Action {{ \
         [Console]::Out.WriteLine(\"word $($EventArgs.CharacterPosition) $($EventArgs.CharacterCount)\"); \
         [Console]::Out.Flush() }}; \
         $said = $voice.SpeakAsync($text); \
         while (-not $said.IsCompleted) {{ Start-Sleep -Milliseconds 40 }}"
    );
    let mut shell = std::process::Command::new("powershell");
    shell.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    shell
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn command(speed: f32) -> std::process::Command {
    let rate = ((speed - 1.0) * 100.0).clamp(-100.0, 100.0) as i32;
    let mut speech = std::process::Command::new("spd-say");
    speech.args(["--wait", "--pipe-mode", "--rate", &rate.to_string()]);
    speech
}

/// "word 12 5": where the word being said starts, and its length.
#[cfg(any(test, not(target_os = "macos")))]
fn told(line: &str) -> Option<(usize, usize)> {
    let (at, len) = line.trim().strip_prefix("word ")?.split_once(' ')?;
    Some((at.parse().ok()?, len.parse().ok()?))
}

/// About where a voice is that doesn't tell: by the time it has had.
#[cfg(any(test, not(target_os = "macos")))]
struct Guess {
    words: Vec<(usize, usize)>,
    /// Units a second.
    pace: f32,
    began: std::time::Instant,
    at: usize,
}

#[cfg(any(test, not(target_os = "macos")))]
impl Guess {
    fn new(text: &str, speed: f32) -> Self {
        let (mut words, mut start, mut unit) = (Vec::new(), None, 0);
        for c in text.chars().chain([' ']) {
            if c.is_whitespace() {
                if let Some(start) = start.take() {
                    words.push((start, unit - start));
                }
            } else {
                start.get_or_insert(unit);
            }
            unit += c.len_utf16();
        }
        Guess {
            words,
            pace: 15.0 * speed,
            began: std::time::Instant::now(),
            at: 0,
        }
    }

    /// The word begun since it was last asked.
    #[cfg(not(target_os = "macos"))]
    fn now(&mut self) -> Option<(usize, usize)> {
        self.after(self.began.elapsed())
    }

    fn after(&mut self, time: Duration) -> Option<(usize, usize)> {
        let said = (time.as_secs_f32() * self.pace) as usize;
        let reached = self.words.partition_point(|(start, _)| *start <= said);
        if reached <= self.at {
            return None;
        }
        self.at = reached;
        self.words.get(reached - 1).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_tells_the_word_it_is_at() {
        assert_eq!(told("word 12 5\r"), Some((12, 5)));
        assert_eq!(told("words"), None);
        assert_eq!(told("word x 5"), None);
    }

    #[test]
    fn a_voice_that_does_not_tell_is_followed_by_time() {
        let mut guess = Guess::new("One 👋 three", 1.0);
        assert!(guess.began.elapsed() < Duration::from_secs(60));
        assert_eq!(guess.after(Duration::ZERO), Some((0, 3)));
        assert_eq!(guess.after(Duration::from_millis(10)), None);
        assert_eq!(guess.after(Duration::from_secs(5)), Some((7, 5)));
        assert_eq!(guess.after(Duration::from_secs(9)), None);
    }
}
