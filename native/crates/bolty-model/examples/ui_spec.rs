//! Prints the UI spec as JSON for the browser build (`scripts/build-wasm.sh`).
fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&bolty_model::ui::ui_spec()).expect("spec serializes")
    );
}
