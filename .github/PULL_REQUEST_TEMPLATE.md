## Summary

<!-- Briefly describe what this pull request changes and why. -->

## Related issue

<!-- Link the issue this pull request addresses, for example: Fixes #123 -->

## Testing

<!-- List the commands you ran or the manual checks you performed, and note anything you could not test. -->

## Checklist

- [ ] The change is focused and matches the linked issue.
- [ ] Rust changes pass `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` (run from `core/`).
- [ ] macOS changes pass `swift test --package-path apps/macos -Xswiftc -warnings-as-errors`.
- [ ] Shell script changes pass `bash -n scripts/*.sh` and `shellcheck scripts/*.sh`.
- [ ] Documentation or community changes are in English and no CHANGELOG file was added (release notes live in GitHub Releases).
- [ ] The Sync Folder stays pure: no Local Cache files or device-local preferences are written into it.
- [ ] No generated build artifacts or unrelated changes are committed.
