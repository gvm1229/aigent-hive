//! The `hive` command. It parses and routes; the other crates do the work.

fn main() {
    println!("hive {}", env!("CARGO_PKG_VERSION"));
}
