# Contributing

## Changes

- **Branches** ideally start from an issue, carry one change each, and land on main through a pull request as one squashed commit.
- **Commits** start with the kind of change and a scope from `.github/tools/commitlint.json`, followed by a short summary.
- **Descriptions** of pull requests and issues stay slim and minimal, about 2–3 sentences on average.
- **Updates** of dependencies arrive from the Renovate bot, one pull request per update.

## Code

- **Comments** state a step's intent, in abstract terms, so they stay accurate as the concrete details change. Every branch and loop carries one, on the line above it.
- **Tests** come first, so a change starts with a test that fails without it, and the implementation then makes it pass.

## Releases

- **Versions** are left to the release-please bot, whose pull request raises the first number for breaking changes, the second for new features, and the third for fixes.
- **Releases** go out when that pull request merges.
- **Binaries** for both kinds of Mac join each release, and the major tag, such as `v0`, moves to it, so workflows on `@v0` take the newest.

## Tests

- **Tools** are rustup, which installs the Rust that `rust-toolchain.toml` names, and ffmpeg for the golden renders.
- **Fixtures** come from `src/fixture.rs` for the unit, integration, golden and Swift tests alike, one value for each part a value plays, with addresses from the example domains RFC 2606 reserves, and a literal stays only where the value itself is under test.
- **Golden images** show how the overlays and rendered frames should look, and a change that alters them fails until its new images are written with `TAPEREC_BLESS=1` and reviewed in the pull request.
