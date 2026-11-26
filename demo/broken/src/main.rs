//! Does not compile on purpose: Cargo's error must show and exit 101 must come back.

fn main() {
    let x: u32 = "not a number";
    println!("{x}");
}
