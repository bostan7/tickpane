## What and why

<!-- What does this change, and why? Link the issue if there is one. -->

## How it was tested

<!-- Tests only against the mocks and test vaults (tools\rig.ps1), never a real account. Say what you ran and what you saw. -->

## Checklist

- [ ] Tests added for new logic (vitest in `src/lib`, `#[cfg(test)]` in Rust)
- [ ] `npm test`, `npm run check` and `cargo test` pass
- [ ] Tested only against the mocks and test vaults, not a real account or real notes
- [ ] No personal data, tokens, secrets or user folder paths in the code, the commits or this text
- [ ] Service calls stay in Rust, and new UI colours and sizes come from `src/app.css`
- [ ] Docs updated, and a line added to `CHANGELOG.md`
