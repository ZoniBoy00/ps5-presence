//! Behaves like etaHEN's RPC server, for trying the app without a console:
//! `cargo run --example fake_ps5 -- 8000 PPSA01284 idle CUSA01589`
//!
//! Every line is sent three times, two seconds apart, then the next one follows.

use std::{io::Write, net::TcpListener, thread, time::Duration};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().and_then(|a| a.parse().ok()).unwrap_or(8000);
    let mut titles: Vec<String> = args.collect();
    if titles.is_empty() {
        titles = vec!["PPSA01284".into(), "idle".into(), "CUSA01589".into()];
    }
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("Listening on 127.0.0.1:{port}");
    let mut lines = titles
        .iter()
        .flat_map(|title| std::iter::repeat_n(title, 3))
        .cycle();
    // One client at a time, like the real one.
    for client in listener.incoming() {
        let mut client = client?;
        println!("Client connected");
        for title in lines.by_ref() {
            let line = if title == "idle" {
                "No game running."
            } else {
                title
            };
            if writeln!(client, "{line}").is_err() {
                println!("Client gone");
                break;
            }
            thread::sleep(Duration::from_secs(2));
        }
    }
    Ok(())
}
