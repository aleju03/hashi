// prints what's read from a running Etterna, each time it changes: cargo run -p osu-reader --example
// etterna_dump (set cap_sys_ptrace on target/debug/examples/etterna_dump first)
use osu_reader::etterna::{attach, Reader, Snapshot};
use std::time::Duration;

fn main() {
    let process = loop {
        match attach() {
            Ok(p) => break p,
            Err(e) => {
                eprintln!("not attached: {e:?}");
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };
    println!("attached: pid {} {} base {:#x} ({})", process.pid, process.exe.display(), process.base, process.layout.version);
    let reader = Reader { mem: &process, base: process.base, layout: process.layout };
    let (mut last, mut judged, mut inputs) = (String::new(), 0u64, 0u64);
    loop {
        match reader.snapshot() {
            Some(s) => {
                // the clock moves on every read, so it only shows with something else
                let quiet = serde_json::to_string(&Snapshot { music_seconds: 0.0, ..s.clone() }).unwrap_or_default();
                if quiet != last {
                    println!("{}", serde_json::to_string(&s).unwrap_or_default());
                    last = quiet;
                }
                if s.play.notes_judged < judged {
                    judged = 0;
                }
                if s.play.inputs < inputs {
                    inputs = 0;
                }
                if let Some((n, notes)) = reader.judged_since(judged) {
                    for j in notes {
                        println!("note row {} col {} {:?}", j.row, j.column, j.offset_ms);
                    }
                    judged = n;
                }
                if let Some((n, events)) = reader.inputs_since(inputs) {
                    for e in events {
                        println!("{} col {} at {:.3}", if e.press { "press" } else { "release" }, e.column, e.song_seconds);
                    }
                    inputs = n;
                }
            }
            None => {
                if std::fs::metadata(format!("/proc/{}", process.pid)).is_err() {
                    println!("Etterna closed");
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
