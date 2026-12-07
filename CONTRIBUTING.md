# Contributing

## Workflow

- **Changes** ideally start as an issue, are made on their own branch, and land on main through a pull request as one squashed commit.

## Style

- **Comments** state a step's intent, in abstract terms, so they stay accurate as the concrete details change.
- **Commits** start with the kind of change and the affected area, followed by a short summary. A version raises its first number for breaking changes, its second for new features, and its third for fixes.
- **Descriptions** of pull requests and issues stay slim and minimal, about 2–3 sentences on average.

## Tests

- **Tools** are rustup, which installs the Rust that `rust-toolchain.toml` names, and ffmpeg for the golden renders.
- **Fixtures** come from `src/fixture.rs` for the unit, integration, golden and Swift tests alike, one value for each part a value plays, with addresses from the example domains RFC 2606 reserves, and a literal stays only where the value itself is under test.
- **Golden images** show how the overlays and rendered frames should look, and a change that alters them fails until its new images are written with `TAPEREC_BLESS=1` and reviewed in the pull request.
