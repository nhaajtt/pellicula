// Reads raw gray 1920x1080 frames from stdin; prints one line per distinct frame:
// video_index seq body_ok(1/0) [header unreadable frames print "H" lines]
#![allow(dead_code)]
use std::io::Read;
#[path = "../../../../crates/pellicula-codec/src/modem.rs"]
mod modem;
use pellicula_format::Layout;
const N: usize = 1920 * 1080;
fn main() {
    let mut stdin = std::io::stdin().lock();
    let mut buf = vec![0u8; N];
    let mut idx = 0u64;
    let mut pending: Option<(pellicula_format::Header, f32, modem::Accumulator, u64)> = None;
    let flush = |p: Option<(pellicula_format::Header, f32, modem::Accumulator, u64)>| {
        if let Some((h, thr, acc, first)) = p {
            let layout = Layout::from_profile(h.profile).unwrap();
            let ok = acc.body(layout, thr).is_ok();
            println!("{} {} {}", first, h.sequence, u8::from(ok));
        }
    };
    while stdin.read_exact(&mut buf).is_ok() {
        match modem::read_header(&buf) {
            None => { println!("{} H", idx); }
            Some((h, thr)) => {
                match &mut pending {
                    Some(p) if p.0 == h => p.2.add(&buf),
                    _ => { flush(pending.take()); pending = Some((h, thr, modem::Accumulator::new(&buf), idx)); }
                }
            }
        }
        idx += 1;
    }
    flush(pending.take());
}
