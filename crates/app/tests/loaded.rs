use app::{Load, LoadKey, LoadValue, Loaded};

fn key(n: u32) -> LoadKey {
    LoadKey::Mixes(n as u8)
}
fn ok() -> Result<LoadValue, String> {
    Ok(LoadValue::Mixes(vec![]))
}
fn put(l: &mut Loaded, n: u32) {
    assert!(l.start(&key(n)));
    l.finish(key(n), ok());
}

#[test]
fn keeps_40_newest() {
    let mut l = Loaded::default();
    for n in 0..41 {
        put(&mut l, n);
    }
    assert_eq!(l.get(&key(0)), Load::Missing);
    assert!(matches!(l.get(&key(1)), Load::Ready(_)));

    // reading key 2 makes it newest, so key 3 goes next
    let _ = l.get(&key(2));
    put(&mut l, 41);
    assert!(matches!(l.get(&key(2)), Load::Ready(_)));
    assert_eq!(l.get(&key(3)), Load::Missing);
}

#[test]
fn failure_not_kept_after_retry() {
    let mut l = Loaded::default();
    let (a, b) = (LoadKey::Mood("chill", 0), LoadKey::Mood("chill", 1));
    assert!(l.start(&a));
    assert_eq!(l.get(&a), Load::Loading);
    l.finish(a.clone(), Err("no".into()));
    assert_eq!(l.get(&a), Load::Failed("no".into()));
    assert!(!l.start(&a));
    assert!(l.start(&b));
}

#[test]
fn ready_shown_at_once() {
    let mut l = Loaded::default();
    put(&mut l, 7);
    assert!(!l.start(&key(7)));
    assert!(matches!(l.get(&key(7)), Load::Ready(_)));
}
