//! Core costs only: this does not measure the window, IME, GPU or language server.
use pado_editor::{Buffer, Syntax};
use std::{hint::black_box, time::Instant};

fn main() {
    println!("MiB,open_ms,edit_p50_us,edit_p95_us,undo_ms,parse_ms,visible_highlight_ms");
    for mib in [1, 10] {
        let line = "fn example() { let value = 42; }\n";
        let original = line.repeat(mib*1024*1024/line.len());
        let clock = Instant::now();
        let mut b = Buffer::from_text(&original);
        let open = clock.elapsed().as_secs_f64()*1000.;
        let mut edits = Vec::new();
        let mut seed = 13u64;
        for _ in 0..1000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let at = (seed as usize)%b.text().len_chars();
            b.break_undo_group();
            let clock = Instant::now();
            black_box(b.edit(at..at,"x"));
            edits.push(clock.elapsed().as_secs_f64()*1_000_000.);
        }
        let clock = Instant::now();
        for _ in 0..1000 { assert!(b.undo().is_some()); }
        let undo = clock.elapsed().as_secs_f64()*1000.;
        assert_eq!(b.text().to_string(),original);
        let clock = Instant::now();
        // Past syntax::MAX_BYTES there is no tree, so the two syntax columns stay empty.
        let (parse,highlight) = match Syntax::new("bench.rs", b.text()) {
            Some(syntax) => {
                let parse = clock.elapsed().as_secs_f64()*1000.;
                let clock = Instant::now();
                black_box(syntax.spans(b.text(),100..140));
                (format!("{parse:.3}"),format!("{:.3}",clock.elapsed().as_secs_f64()*1000.))
            }
            None => ("-".into(),"-".into()),
        };
        edits.sort_by(f64::total_cmp);
        println!("{mib},{open:.3},{:.3},{:.3},{undo:.3},{parse},{highlight}",edits[500],edits[950]);
    }
}
