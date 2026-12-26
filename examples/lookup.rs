//! Prints what the title databases know: `cargo run --example lookup -- PPSA01284`

use ps5_presence::lookup::{Lookup, OnlineLookup};

fn main() {
    let mut lookup = OnlineLookup::new(None);
    for id in std::env::args().skip(1) {
        println!("{id}: {:?}", lookup.lookup(&id));
    }
}
