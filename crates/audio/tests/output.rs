use audio::SoundOutput;
use audio::output::stage::{Marker, OutputStage, StageShared};
use audio::output::{HeadlessOut, headphones_left};
use std::sync::Arc;

fn out(headphones: bool, name: &str) -> SoundOutput {
    SoundOutput {
        headphones,
        name: name.into(),
        bluetooth: false,
        spec: None,
        server: None,
    }
}

// The player loop (Task 04.23) pauses when this says so; the end-to-end headless player test lands with it.
#[test]
fn unplugging_headphones_pauses() {
    let phones = out(true, "Headphones");
    let speaker = out(false, "Speakers");
    assert!(headphones_left(Some(&phones), Some(&speaker)));
    assert!(!headphones_left(Some(&speaker), Some(&out(false, "HDMI"))));
    assert!(!headphones_left(Some(&speaker), Some(&phones)));
    assert!(!headphones_left(Some(&phones), Some(&out(true, "Other headphones"))));
    // the watch can't tell any more: keep going as before
    assert!(!headphones_left(Some(&phones), None));
}

#[test]
fn pausing_keeps_the_heard_position() {
    let rate = 48_000;
    let (mut ring, ring_out) = rtrb::RingBuffer::new(rate as usize * 4);
    let (mut marks, marks_out) = rtrb::RingBuffer::new(8);
    let shared = Arc::new(StageShared::default());
    let headless = HeadlessOut::new(OutputStage::new(
        rate,
        ring_out,
        marks_out,
        shared.clone(),
        audio::SpectrumTap::new(rate),
    ));
    marks
        .push(Marker {
            at_frame: 0,
            voice: 1,
            song_ms: 0.0,
            ms_per_frame: 1000.0 / rate as f64,
        })
        .unwrap();
    for _ in 0..rate * 2 {
        ring.push(0.1).unwrap();
    }
    assert_eq!(headless.pull_ms(500).len(), 2 * 24_000);
    shared.set_paused(true);
    headless.pull_ms(20); // the fade out
    let at = shared.position_ms();
    assert!((500..=520).contains(&at));
    let quiet = headless.pull_ms(200);
    assert!(quiet.iter().all(|&s| s == 0.0));
    assert_eq!(shared.position_ms(), at);
}

#[test]
fn headless_returns_early_when_the_engine_is_done() {
    let rate = 48_000;
    let (mut ring, ring_out) = rtrb::RingBuffer::new(1024);
    let (_marks, marks_out) = rtrb::RingBuffer::new(8);
    let shared = Arc::new(StageShared::default());
    let headless = HeadlessOut::new(OutputStage::new(
        rate,
        ring_out,
        marks_out,
        shared.clone(),
        audio::SpectrumTap::new(rate),
    ));
    for _ in 0..200 {
        ring.push(0.1).unwrap();
    }
    shared.set_decoded_all(true);
    let t = std::time::Instant::now();
    let got = headless.pull(48_000);
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(got.len(), 2 * 48_000);
    assert!(shared.take_ended());
}

#[test]
fn server_name_is_known_on_every_system() {
    let name = audio::output::server_host_name();
    assert!(
        name.is_some_and(|n| ["PipeWire", "PulseAudio", "ALSA", "Windows audio", "Core Audio"].contains(&n.as_str()))
    );
}
