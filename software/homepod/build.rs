//! Build script: compiles the Slint screens of the app.

fn main() {
    slint_build::compile("ui/main.slint").unwrap();
}
