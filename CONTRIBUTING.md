# Contributing

## Workflow

- **Changes** ideally start as an issue, are made on their own branch, and land on main through a pull request as one squashed commit.

## Style

- **Comments** state a step's intent, in abstract terms, so they stay accurate as the concrete details change.
- **Commits** start with the kind of change and the affected area, followed by a short summary. A version raises its first number for breaking changes, its second for new features, and its third for fixes.
- **Descriptions** of pull requests and issues stay slim and minimal, about 2–3 sentences on average.

## Tests

- **Golden images** in `tests/golden/` hold how the overlays and rendered frames look. A change that alters them fails with the image found and its difference in `out/golden-failures/`, also uploaded by CI; `TAPEREC_BLESS=1 ./test.sh test` writes the new references, which the pull request's diff then shows for review.
