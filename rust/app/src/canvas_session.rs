use loom_bridge::{LoomBridgeAnswer, border, find, keep};
use std::sync::Mutex;
use telegram_canvas_editing::{Session, wire};

fn open(_: u64, input: &[u8]) -> LoomBridgeAnswer {
    keep(|_: &Mutex<Session>| 0, || wire::open(input).map(Mutex::new))
}

fn step(id: u64, input: &[u8], output: &mut [u8]) -> bool {
    let Some(kept) = find::<Mutex<Session>>(id) else { return false };
    let Ok(mut session) = kept.lock() else { return false };
    wire::step_with_snapshot(&mut session, input, output, |bytes| {
        let kept = loom_bridge::bytes(|| Some(bytes));
        (kept.state == 0 && kept.id != 0).then_some(kept.id)
    })
}

fn hit(_: u64, input: &[u8], output: &mut [u8]) -> bool {
    wire::hit(input, output)
}

border! {
    answer telegram_canvas_session_open = open;
}

border! {
    fill telegram_canvas_session_step = step;
    fill telegram_canvas_session_hit = hit;
}

#[test]
fn canvas_overflow_owns_exact_bytes_until_freed() {
    use loom_bridge::{loom_bridge_free, loom_bridge_read};

    let side = 500_f64.to_bits();
    let bytes = |words: &[u64]| words.iter().flat_map(|word| word.to_ne_bytes()).collect::<Vec<_>>();
    let session = open(0, &bytes(&[side, side, side, side, 0, 0, 0, 0, 0, 0, 0, 3, 1, 0, 0]));
    assert_ne!(session.id, 0);
    let mut out = [0; 8 * wire::STEP_WORDS];
    assert!(step(session.id, &bytes(&[30, 9]), &mut out));
    let mut typed = bytes(&[35, side, side, 4096]);
    typed.extend([b'x'; 4096]);
    assert!(step(session.id, &typed, &mut out));
    let count = usize::try_from(u64::from_ne_bytes(out[..8].try_into().unwrap())).unwrap();
    let id = u64::from_ne_bytes(out[8..16].try_into().unwrap());
    assert!(count > wire::STEP_WORDS && id != 0 && id != session.id);
    assert!(loom_bridge_free(session.id));
    let mut raw = vec![0; count.checked_mul(8).unwrap()];
    assert!(!loom_bridge_read(id, raw.as_mut_ptr(), raw.len() - 1));
    assert!(loom_bridge_read(id, raw.as_mut_ptr(), raw.len()));
    assert_eq!(raw[..8], out[..8]);
    assert!(raw.ends_with(&[b'x'; 4096]));
    assert!(loom_bridge_free(id));
    assert!(!loom_bridge_read(id, raw.as_mut_ptr(), raw.len()));
    assert!(!loom_bridge_free(id));
}
