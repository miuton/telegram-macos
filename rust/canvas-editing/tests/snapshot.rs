use telegram_canvas_editing::{Content, Item, Session, Setup, ToolSettings, flag, wire};

fn draft(count: usize) -> Session {
    let items = (1..=count).map(|id| Item {
        id: id as i64, payload: 7, position: [500.0; 2], scale: 1.0, rotation: 0.0,
        mirrored: false, reference: [1000.0; 2], measured: [50.0; 2],
        content: Content::Sticker { base: [50.0; 2], camera_inset: false },
    }).collect();
    Session::new(Setup {
        view: [500.0; 2], image: [1000.0; 2], settings: ToolSettings::default(),
        max_links: 3, max_reactions: 1, touches: vec![], items,
    })
}

fn bytes(words: &[u64]) -> Vec<u8> {
    words.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn decode(buffer: &[u8]) -> Vec<u64> {
    let count = u64::from_ne_bytes(buffer[..8].try_into().unwrap()) as usize;
    buffer[..count * 8].as_chunks::<8>().0.iter().copied().map(u64::from_ne_bytes).collect()
}

fn oracle(s: &Session) -> Vec<u64> {
    let mut length = [0; 8];
    assert!(wire::list(s, &mut length));
    let mut result = vec![0; 8 * u64::from_ne_bytes(length) as usize];
    assert!(wire::list(s, &mut result));
    decode(&result)
}

// Walk the Swift page, effect and release cursor independently of Writer.
fn tail(words: &[u64]) -> (&[u64], &[u64]) {
    let mut i = 57;
    if words[55] & 8 != 0 {
        i += 3;
        if words[i - 1] != 0 {
            i += 5;
        }
        i += 1 + 5 * words[i] as usize;
    }
    i += match words[i] {
        0 | 3 | 4 => 1,
        1 | 5 => 12,
        2 => 3,
        _ => panic!("invalid stroke"),
    };
    i += 2; // ask and id
    assert_eq!(words[i], 0, "unexpected delta alongside list");
    let count = words[i + 1] as usize;
    words[i + 2..].split_at(count)
}

fn send(s: &mut Session, input: &[u64], snapshot: bool) -> Vec<u64> {
    let mut output = vec![0xa5; 8 * (wire::STEP_WORDS + s.held())];
    let mut kept = None;
    assert!(wire::step_with_snapshot(s, &bytes(input), &mut output, |raw| {
        kept = Some(raw);
        Some(0xfeed_beef_1234_5678)
    }));
    let words = if let Some(raw) = kept {
        assert!(raw.len() > output.len());
        assert_eq!(&output[..16], bytes(&[(raw.len() / 8) as u64, 0xfeed_beef_1234_5678]));
        assert!(output[16..].iter().all(|&b| b == 0xa5));
        assert_eq!(decode(&raw).len() * 8, raw.len());
        decode(&raw)
    } else {
        decode(&output)
    };
    assert_eq!(words[0] as usize, words.len());
    if snapshot {
        assert!(input[0] == 35 || words[1] & flag::LIST_CHANGED != 0);
        assert_eq!(tail(&words).1, &oracle(s)[1..]);
    }
    words
}

#[test]
fn shared_payload_does_not_bound_the_reply() {
    let mut s = draft(2048);
    assert_eq!(s.held(), 1);
    assert!(!wire::step_with_snapshot(&mut s, &bytes(&[17]), &mut [0; 256 * 8], |_| unreachable!()));
    assert!(!wire::step_with_snapshot(&mut s, &[0; 7], &mut [0; 257 * 8], |_| unreachable!()));
    assert!(!s.editing.can_undo());
    assert_eq!(s.editing.entities.len(), 2048);
    send(&mut s, &[17], true);
    let restored = send(&mut s, &[15], true);
    assert_eq!(tail(&restored).1.len(), 2 + 2048 * 15);
    send(&mut s, &[16], true);
    assert!(s.editing.entities.is_empty());
    assert_eq!(s.held(), 1);
    let closed = send(&mut s, &[42], false);
    assert_eq!(closed[1], flag::CLOSED);
    assert_eq!(tail(&closed), (&[7_u64][..], &[][..]));
    assert_eq!(oracle(&s), [3, 0, 0]);
    assert_eq!(s.held(), 0);
    assert_eq!(tail(&send(&mut s, &[42], false)), (&[][..], &[][..]));
}

fn typed(text: &str) -> Vec<u64> {
    let mut input = bytes(&[35, 40.0_f64.to_bits(), 20.0_f64.to_bits(), text.len() as u64]);
    input.extend_from_slice(text.as_bytes());
    input.resize(input.len().next_multiple_of(8), 0);
    input.as_chunks::<8>().0.iter().copied().map(u64::from_ne_bytes).collect()
}

#[test]
fn typed_is_not_a_stringless_delta_even_on_the_same_page() {
    let mut s = draft(0);
    send(&mut s, &[30, 9], true);
    send(&mut s, &typed("x"), true);
    let text = "🖌界".repeat(8193);
    let result = send(&mut s, &typed(&text), true);
    assert_eq!(result[1] & flag::LIST_CHANGED, 0);
    let list = tail(&result).1;
    assert_eq!(list[23], text.len() as u64);
    assert_eq!(&bytes(&list[24..])[..text.len()], text.as_bytes());
    assert_eq!(send(&mut s, &typed(&text), false), [2, flag::UNCHANGED]);
    send(&mut s, &[36, 1], false);
    send(&mut s, &[15], true);
    assert!(s.editing.entities.is_empty());
    send(&mut s, &[16], true);
    assert_eq!(&oracle(&s)[1..], list);
}

#[test]
fn point_idle_and_abandoned_redo() {
    let mut s = draft(0);
    let x = 50_f64.to_bits();
    send(&mut s, &[18], false);
    assert_eq!(send(&mut s, &[18], false), [2, flag::UNCHANGED]);
    for number in [1, 2] {
        send(&mut s, &[0, x, x, 1, number], false);
        let drag = send(&mut s, &[1, 150_f64.to_bits(), x], false);
        assert_eq!(&drag[..2], &[4, flag::POINT_ONLY]);
        let up = send(&mut s, &[2], true);
        assert_eq!(tail(&up).1, &[1, number, 0, 0]);
        if number == 1 {
            send(&mut s, &[15], true);
        } else {
            assert_eq!(tail(&up).0, &[1]);
        }
    }
    assert_eq!(tail(&send(&mut s, &[42], false)).0, &[2]);
}

#[test]
fn delta_stays_small_and_hold_registers_fill_before_release() {
    let mut s = draft(2048);
    let flip = send(&mut s, &[22, 1], false);
    assert_eq!(flip[1] & flag::LIST_CHANGED, 0);
    assert_eq!(&flip[flip.len() - 17..][..4], &[1, 1, 7, 1]);
    assert!(s.editing.entities[0].mirrored);
    let x = 30_f64.to_bits();
    send(&mut s, &[0, x, x, 1, 8], false);
    let fill = send(&mut s, &[3, 9], true);
    assert_eq!(tail(&fill).0, &[8]);
    assert_eq!(&tail(&fill).1[..4], &[1, 9, 6, 2048]);
    assert_eq!(tail(&send(&mut s, &[42], false)).0, &[7, 9]);
}

#[test]
fn refused_retention_never_publishes_a_descriptor_or_replays_undo() {
    for failed in [None, Some(0)] {
        let mut s = draft(2048);
        send(&mut s, &[17], true);
        let mut output = vec![0xa5; 8 * (wire::STEP_WORDS + s.held())];
        let mut attempted = false;
        assert!(!wire::step_with_snapshot(&mut s, &bytes(&[15]), &mut output, |raw| {
            attempted = true;
            assert_eq!(tail(&decode(&raw)).1.len(), 2 + 2048 * 15);
            failed
        }));
        assert!(attempted && output.iter().all(|&b| b == 0xa5));
        assert_eq!(s.editing.entities.len(), 2048);
        assert!(s.editing.can_redo());
    }
}

#[test]
fn invalid_text_length_and_utf8_are_rejected_before_mutation() {
    let mut s = draft(0);
    send(&mut s, &[30, 9], true);
    let before = oracle(&s);
    for len in [1, u64::MAX] {
        let input = bytes(&[35, 0, 0, len, 255]);
        assert!(!wire::step_with_snapshot(&mut s, &input, &mut [0; 2048], |_| unreachable!()));
        assert_eq!(oracle(&s), before);
    }
}

// Wire only. Include a consumer copy for owned output and the Swift list sizing loop for legacy.
#[test]
#[ignore = "manual release timing"]
fn wire_cost() {
    use std::{hint::black_box, time::Instant};
    for case in ["idle", "point", "small", "large"] {
        let iterations = if case == "large" { 200 } else { 20_000 };
        for combined in [false, true, true, false] {
            let mut s = draft(if case == "large" { 2048 } else { 1 });
            let x = 30_f64.to_bits();
            let pair = match case {
                "idle" => [bytes(&[18]), bytes(&[18])],
                "point" => {
                    send(&mut s, &[0, x, x, 1, 8], false);
                    [bytes(&[1, 150_f64.to_bits(), x]), bytes(&[1, x, x])]
                }
                _ => {
                    send(&mut s, &[17], true);
                    [bytes(&[15]), bytes(&[16])]
                }
            };
            let mut out = vec![0; 8 * (wire::STEP_WORDS + s.held())];
            let start = Instant::now();
            for input in pair.iter().cycle().take(iterations) {
                if combined {
                    let mut kept = None;
                    assert!(wire::step_with_snapshot(&mut s, input, &mut out, |raw| {
                        kept = Some(raw);
                        Some(1)
                    }));
                    black_box(&out);
                    if let Some(raw) = kept {
                        let mut consumer = vec![0u8; raw.len()];
                        black_box(&mut consumer).copy_from_slice(black_box(&raw));
                        black_box(consumer);
                    }
                } else {
                    assert!(wire::step(&mut s, input, &mut out));
                    let flags = u64::from_ne_bytes(black_box(&out)[8..16].try_into().unwrap());
                    if flags & flag::LIST_CHANGED != 0 {
                        let mut list = vec![0; 256 * 8];
                        assert!(wire::list(&s, &mut list));
                        let size = u64::from_ne_bytes(list[..8].try_into().unwrap()) as usize;
                        if size > 256 {
                            list = vec![0; size * 8];
                            assert!(wire::list(&s, &mut list));
                        }
                        black_box(list);
                    }
                }
            }
            eprintln!("{case} combined={combined} {} ns/step", start.elapsed().as_nanos() / iterations as u128);
        }
    }
}

#[test]
fn saved_tools_and_every_touch_action_survive_clear_undo() {
    let side = 500_f64.to_bits();
    let saved = [0.1_f64, 0.2, 0.3, 1.0, 0.4].map(f64::to_bits);
    let mut setup = vec![side, side, side, side, 2, 1];
    setup.extend(saved);
    setup.extend([0, 0, 0, 0, 0, 3, 1, 9]);
    let mut expected = vec![9];
    for action in 0..9 {
        expected.extend([100 - action, action]);
    }
    expected.push(0);
    setup.extend_from_slice(&expected[1..]);
    let mut s = wire::open(&bytes(&setup)).unwrap();
    send(&mut s, &[17], true);
    let restored = send(&mut s, &[15], true);
    assert_eq!(restored[2], 2);
    assert_eq!(restored[3..8], saved);
    assert_eq!(tail(&restored).1, expected.as_slice());
}

#[test]
fn exact_capacity_is_inline_and_one_byte_short_retains_identical_bytes() {
    let restore = || {
        let mut s = draft(64);
        send(&mut s, &[17], true);
        s
    };
    let expected = bytes(&send(&mut restore(), &[15], true));
    for short in [0, 1] {
        let mut out = vec![0; expected.len() - short];
        let mut owned = None;
        assert!(wire::step_with_snapshot(&mut restore(), &bytes(&[15]), &mut out, |raw| {
            owned = Some(raw);
            Some(17)
        }));
        assert_eq!(owned.is_some(), short == 1);
        assert_eq!(owned.unwrap_or(out), expected);
    }
}

#[test]
fn bubble_drag_and_flip_deltas_match_the_full_ordered_list() {
    let mut s = draft(0);
    let n = f64::to_bits;
    send(&mut s, &[31, 11, 3, n(100.), n(100.), n(0.3), n(0.25), n(60.), n(30.)], true);
    send(&mut s, &[0, n(250.), n(250.), 1, 99], false);
    for command in [&[1, n(282.), n(250.)][..], &[21][..]] {
        let delta = send(&mut s, command, false);
        let expected = oracle(&s);
        assert_eq!(&expected[..4], &[25, 0, 1, 11]);
        assert_eq!(expected[6], n(564.));
        assert_eq!(expected[23], n(if command[0] == 1 { 0.25 } else { 0.75 }));
        assert_eq!(&delta[delta.len() - 23..delta.len() - 1], &expected[3..]);
        if command[0] == 1 {
            send(&mut s, &[2], false);
        }
    }
}
