//! Kept as a tiny sanity target; the full suite lives in
//! `async_generator_tests.rs`.

#[test]
fn crate_loads() {
    assert_eq!(
        gudea_javascript::eval_program("1 + 1")
            .unwrap()
            .to_debug_string(),
        "2"
    );
}
