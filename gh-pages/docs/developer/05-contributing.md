---
title: Contributing
description: How to send a change to Local Desktop, what goes into the pull request, and how its label makes the next release.
---

You can help without knowing Rust or Android: with this manual, the website, or a bug report that has a [log](/docs/developer/reading-the-logs).

## Find something to work on

- **Bugs and ideas:** [GitHub issues](https://github.com/localdesktop/localdesktop.github.io/issues). Write a comment before you start on something big.
- **Questions and plans:** [GitHub Discussions](https://github.com/localdesktop/localdesktop.github.io/discussions).
- **The manuals:** **Edit this page** is at the bottom of every page. [Writing the manuals](/docs/developer/writing-the-manuals) has the rules.

## Make the change

1. Fork the repository and create a branch from `main`.
2. [Build the app](/docs/developer/building-the-app) and [run it on a phone](/docs/developer/running-and-debugging).
3. Change one thing per pull request. A bug fix and a cleanup are two.
4. Test on a real device, also what a coding agent wrote.

## Write the pull request

- **Title:** what changes for the user, such as "Ask before turning on the keyboard shortcuts service". It becomes the commit message.
- **Description:** a short list of the changes, a link to the issue, and the phone and Android version of your test. **It becomes the release notes**, so write it for users.
- **Pictures:** a screenshot or a recording of everything that can be seen.

## The release label

A pull request to `main` needs exactly one of these labels. If you can't set it, a maintainer does.

| Label | Version |
|---|---|
| `release:breaking` | Major, from 4.1.1 to 5.0.0 |
| `release:feature` | Minor, from 4.1.1 to 4.2.0 |
| `release:bugfix`, `release:patch`, `release:improvement`, `release:optimisation` | Patch, from 4.1.1 to 4.1.2 |
| `release:docs` | No release |

Changes to nothing but `gh-pages/`, `vscode-extension/`, `.vscode/` and the files for coding agents need no label, and make no release.

### What happens after you label it

1. GitHub writes the version into `Cargo.toml` and `Cargo.lock` on your branch, and builds a signed APK. It is in the Actions run, and installs over the version from GitHub Releases without touching your Linux.
2. The merge makes the tag, such as `v4.1.2`.
3. The tag builds the APKs, the AAB and the [User Manual](/docs/developer/writing-the-manuals), and publishes them as a GitHub Release.
4. The AAB goes to Google Play, for everybody, as soon as Google has reviewed it.

**From a fork,** step 1 doesn't work, because forks have no access to the signing key. Raise the version in both files yourself. The APK for testing is the one you built.
