//! Reads a 16 kHz mono WAV as a dictation: `dictate MODEL_ID FILE [LANGUAGE]`.

use dragent_speech::{catalog, play, store, Control, Event, Setup};

fn main() {
    env_logger::init();
    if dragent_speech::run_if_requested() {
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let model = catalog::find(&args[1]).expect("a model of the catalog");
    store::download(model);
    while let store::State::Downloading { done, total } = store::state(model) {
        eprintln!("downloading {done} of {total}");
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    let bytes = std::fs::read(&args[2]).expect("the WAV file");
    let data = bytes.windows(4).position(|name| name == b"data").expect("a WAV file");
    let sound: Vec<f32> = bytes[data + 8..]
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect();
    let setup = Setup {
        model,
        language: args.get(3).cloned(),
        microphone: None,
        skip_silence: true,
        drop_fillers: true,
        words: Vec::new(),
        cpu: std::env::var_os("CPU").is_some(),
    };
    let began = std::time::Instant::now();
    play(&setup, sound, &Control::default(), &mut |event| {
        if !matches!(event, Event::Level(_)) {
            println!("{:.2?} {event:?}", began.elapsed());
        }
    });
}
