## Development Workflow

**IMPORTANT**: After any code change, bug fix, or feature addition/removal, you MUST complete all of these steps:

1. **Update README.md** if the change affects:
   - Usage examples or commands
   - Installation instructions
   - Configuration options
   - Available features

2. **Update CHANGELOG.md**:
   - Add new version number following semantic versioning (MAJOR.MINOR.PATCH)
   - Add entry under appropriate category (Added, Changed, Fixed, Removed)
   - Include date in format YYYY-MM-DD
   - Keep the semantic version in sync in `Cargo.toml`, `package.json`, and `src-tauri/tauri.conf.json` so pushing to `master` automatically builds and publishes a new Windows `.exe` GitHub Release

3. **Commit and push changes**:
   - Use `git add` to stage all modified files (README.md, CHANGELOG.md, and code files)
   - Create descriptive commit message following existing style
   - Push to remote repository with `git push`

4. **Clean Rust/Tauri build artifacts**:
   - Run `cargo clean` after each `git push` to free disk space so build artifacts in `target/` do not sit on disk taking space.
