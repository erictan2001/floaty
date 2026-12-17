## Description

<!-- Briefly describe the purpose of this change and the problem it solves. -->

## Type of Change

- [ ] Bug fix (non-breaking change which fixes an issue)
- [ ] New feature or widget (non-breaking change which adds functionality)
- [ ] Refactor or code cleanup
- [ ] Documentation update
- [ ] CI/CD or tooling enhancement

## Quality Checklist

- [ ] Change is scoped to one concern/subsystem (no unrelated sweep edits)
- [ ] Added or updated a regression test (`cargo test`, Vitest / `happy-dom`, or `verify/` probe)
- [ ] `npm run lint` passes (`format:check`, `check:plugins`, `check:version`, `check:contracts`, `tsc --noEmit`)
- [ ] `npm run check:examples` and `npm test` pass
- [ ] `npm run build` succeeds cleanly
- [ ] `cargo fmt --manifest-path src-tauri/Cargo.toml --check`, `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`, and `cargo test --manifest-path src-tauri/Cargo.toml` pass
- [ ] Does not perform destructive operations on real desktop files without user confirmation
- [ ] Updated canonical owner doc or `CHANGELOG.md` if applicable (without duplicating tables/counts)
