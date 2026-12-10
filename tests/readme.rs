//! The README's setup code, checked against the example app.

/// CI builds the example app, so the setup code the README tells developers to copy compiles. Each
/// paragraph of a block is in the example as it is, and its `use` lines are among the example's
/// imports. At a glance sums calls up a line each, and the code under Testing goes in tests, which
/// the example doesn't have.
#[test]
fn the_readme_setup_code_is_the_example_apps() {
    let example: Vec<&str> = include_str!("../examples/sentry-demo/main.rs")
        .lines()
        .map(str::trim)
        .collect();
    let (_, setup) = include_str!("../README.md")
        .split_once("\n## Contents")
        .expect("the README has a Contents section after At a glance");
    let (setup, _) = setup
        .split_once("\n## Testing")
        .expect("the README has a Testing section");

    for block in setup.split("```rust\n").skip(1) {
        let block = block.split_once("```").expect("the block ends").0;
        for paragraph in block.split("\n\n") {
            let lines: Vec<&str> = paragraph.lines().map(str::trim).collect();
            assert!(
                example.windows(lines.len()).any(|window| window == lines),
                "examples/sentry-demo/main.rs lacks this README code:\n{paragraph}"
            );
        }
    }
}
