//! Build script: compiles the Slint screens of the aux deck.

fn main() {
    slint_build::compile("ui/main.slint").unwrap();
}
