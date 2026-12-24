# Contributing

## Changes

- **Branches** ideally start from an issue with `gh issue develop <number> --name <branch>`, which links the branch and moves the issue to In Progress. A draft pull request follows with the first push, and each branch carries one change and lands on main through a pull request as one squashed commit.
- **Commits** start with the kind of change and a scope from `.github/tools/commitlint.json`, followed by a short summary.
- **Descriptions** of pull requests and issues stay slim and minimal, about 2–3 sentences on average.
- **Updates** of dependencies arrive from the Renovate bot, one pull request per package or per group of packages that ship together.

## Code

- **Comments** state a step's intent in abstract, positive terms, naming what the code does, so they stay accurate as the concrete details change. Every branch and loop carries one, on the line above it.
- **Tests** come first, so a change starts with a test that fails without it, and the implementation then makes it pass.

## Tests

- **Bodies** check one behavior each, in setup, action and check set apart by blank lines.
- **Fixtures** live in one shared place per repo and use the example values the RFCs reserve for documentation, so every test draws from one neutral source.
- **Names** state the behavior under test, and a comment above each test repeats it as a sentence.
