use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use platform::bot::{BotAudio, PcmSource};
use std::io::Read;

struct Fake(Mutex<Vec<[i16; 1920]>>);
impl BotAudio for Fake {
    fn route(&self, _: bool) {}
    fn next_frame(&self) -> Option<[i16; 1920]> {
        let mut v = self.0.lock().unwrap();
        (!v.is_empty()).then(|| v.remove(0))
    }
}

fn source(frames: Vec<[i16; 1920]>) -> PcmSource {
    PcmSource::new(Arc::new(Fake(Mutex::new(frames))))
}

#[test]
fn frames_read_as_le_f32() {
    let mut f = [0i16; 1920];
    f[0] = 16384;
    f[1] = -16384;
    let mut s = source(vec![f]);
    let mut buf = [0u8; 8];
    assert_eq!(s.read(&mut buf).unwrap(), 8);
    assert_eq!(buf[..4], 0.5f32.to_le_bytes());
    assert_eq!(buf[4..], (-0.5f32).to_le_bytes());
}

#[test]
fn rest_of_a_frame_is_kept() {
    let mut s = source(vec![[0; 1920]]);
    let mut buf = vec![1u8; 7000];
    assert_eq!(s.read(&mut buf).unwrap(), 7000);
    assert_eq!(s.read(&mut buf).unwrap(), 680);
}

#[test]
fn no_frame_reads_silence_not_end() {
    let mut s = source(vec![]);
    let mut buf = vec![1u8; 7680];
    assert_eq!(s.read(&mut buf).unwrap(), 7680);
    assert!(buf.iter().all(|b| *b == 0));
}

#[test]
fn routed_off_ends() {
    let mut s = source(vec![]);
    s.end_flag().store(true, Ordering::Relaxed);
    assert_eq!(s.read(&mut [0u8; 16]).unwrap(), 0);
}
