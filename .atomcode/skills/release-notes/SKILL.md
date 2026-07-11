---
name: release-notes
description: Generate release notes from git history since the last tag. Call when preparing a release.
disable-model-invocation: true
---

## Recent Changes
- Commits since last tag: !`git log $(git describe --tags --abbrev=0 2>/dev/null || echo "HEAD~10")..HEAD --oneline`
- Last tag: !`git describe --tags --abbrev=0 2>/dev/null || echo "(no tags yet)"`
- Current version: !`grep '^version =' Cargo.toml | head -1`

Generate semantic release notes:
1. Group commits by conventional commit type (feat, fix, docs, refactor, test, chore)
2. Write user-friendly descriptions for each change (not just the commit message)
3. Highlight breaking changes and new features
4. Format as markdown with sections:
   - **Summary** — one-liner for the release
   - **New Features** — list with descriptions
   - **Bug Fixes** — list with descriptions
   - **Internal Changes** — refactors, test additions, chore
   - **Full Changelog** — link to compare URL
5. Suggest the next SemVer bump based on changes (PATCH for fixes, MINOR for features, MAJOR for breaking)