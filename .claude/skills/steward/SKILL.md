---
name: steward
description: How to take a Tellycine pull request from push to release. Covers what CI does and doesn't check, the screenshot bot's commits, release files, merging, and confirming the GitHub release and the Google Play upload. Read it before acting on CI or review events on a Tellycine PR, and before merging or releasing.
---

# Steward: Tellycine pull requests

Tellycine is released from `main`. Merging a PR that bumps `versionName` publishes a GitHub release and uploads to Google Play, so keep the PR releasable the whole way through.

## Before each push

CI doesn't run the app's tests. Android CI runs `:core:test` and builds the APKs, and the Screenshots workflow runs only the screenshot tests. Run these yourself before pushing anything that touches app code:

```bash
./gradlew :core:test :app:testDebugUnitTest
```

- To run the tests again after a change outside the source (a flaky test, the environment), add `--rerun`: otherwise Gradle reports the cached result.
- Running the tests rewrites the screenshots. Don't commit them; the bot does (below):
  `git checkout -- docs/images fastlane/metadata/android/en-GB/images`
- For a fix, show the test failing on the old code first, then passing.
- **Robolectric downloads:** the first app test fetches Robolectric's Android jars (`android-all-instrumented`, about 150–200 MB each) from Maven Central, which sometimes answers 429 for them. Retrying later works. If you fetch them another way, put them in `~/.m2/repository` and check them against Maven Central's `.sha1` first.

## The screenshot bot

- After a push that changes `app/src/test/**`, the Screenshots workflow renders the screenshots. When they changed, it commits "Update documentation screenshots" to the branch.
- That commit should only change PNGs under `docs/images/screens` and `fastlane/metadata/android/en-GB/images`. Check it before merging:
  `git diff --name-only <your commit> <bot commit> | grep -v '\.png$'` should print nothing.
- CI on the bot's commit shows "action required" or doesn't run, because commits pushed by GitHub Actions don't start workflows. That's expected. What counts is CI on your own last commit: Android CI and Screenshots succeeded on it, and the bot's commit after it is PNG-only.
- To push after the bot has committed, merge the remote branch in first. Never force-push over it.

## Releases

A release is a PR that bumps the version, with all of these:

- `versionCode` (+1) and `versionName` in `app/build.gradle.kts`. Use a patch version for fixes and a minor version for features.
- `release-notes/v<versionName>.md`: what changed, for the people using the app.
- `fastlane/metadata/android/en-GB/changelogs/<versionCode>.txt`: Google Play's "What's new", at most 500 characters. Check it with `python3 .github/scripts/play.py notes`; the Release workflow refuses to publish if it's missing or too long.
- Changes to `docs/` where behaviour or settings changed.

### The webOS app

`webos/` is released separately, by the webOS workflow, which also lints, tests and builds it. Android CI, Screenshots and the Android Release workflow ignore changes there.

- A release is a PR that changes the version in `webos/Cargo.toml` (with `Cargo.lock`) and `webos/ipk/appinfo.json`, and adds `webos/release-notes/v<version>.md`. Merging publishes `webos-v<version>`.
- It must never be marked "latest". After one, check `gh api repos/harborsyntax/tellycine/releases/latest --jq .tag_name` still gives the Android version.
- Before each push that touches it, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` in `webos/`.

## Merging

- Merge only when the user asks.
- Merge only when CI is green on your last commit, the bot's commits after it are PNG-only, and there are no conflicts.
- Use a merge commit (`merge_method: merge`) with the expected head SHA, so nothing pushed since is merged unseen.

## After merging

1. **Release workflow on `main`:** check its `release` job published `v<versionName>`, with `tellycine-v<versionName>.apk`, `.apk.sha256`, `.aab` and `tellycine.apk`. That last one is what TVs update from with Downloader, at `github.com/harborsyntax/tellycine/releases/latest/download/tellycine.apk`.
2. **Google Play:** check the `google-play` job uploaded the bundle to `alpha` (closed testing) and sent it for review. Reaching testers waits on Google's review. Production is promoted by hand in Play Console; the service account can only release to testing tracks.
   - If it failed, the GitHub release is already out: fix the cause and use "Re-run failed jobs".
3. **Work branch:** restart it from the new `main` (`git checkout -B <branch> origin/main`) and force-push. This is only safe once everything on the branch is merged.

## Never

- Commit or send anywhere a user's guide, playlist or provider URL: Xtream URLs contain logins.
- Ask for, paste or commit secrets: the keystore and its passwords, the Play service account key, or the TMDB key. They're repository secrets only.
- Skip, disable or quarantine a test to get green, or push an empty commit to start CI.

## Known traps

- **Regular expressions:** Android's ICU engine rejects a bare `}` that the JVM accepts, so escape it. `RegexPortabilityTest` checks every `Regex(...)` literal in core and app.
- **DataStore in tests:** it writes on the main looper. When waiting on a setting in a Compose test, call `compose.waitForIdle()` inside `waitUntil`.
- **Compose lists rebuilt while focus moves into them:** wrap the list in `key(...)` of what rebuilds it, or Compose can throw "Place was called on a node which was placed already".
- **Refreshes and playback:** refresh work that could compete with a playing stream goes through `Pacer` and `Throttle` in `GiveWay.kt`.
