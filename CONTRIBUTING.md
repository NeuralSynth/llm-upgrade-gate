# Contributing

Bug reports, fixes and results from other LLM servers are all welcome.

> **Never post real recordings.** They contain real prompts and responses. Reproduce the problem with made-up requests, and check logs for API keys and private addresses.

## Report a problem

[Open an issue](https://github.com/NeuralSynth/llm-upgrade-gate/issues/new/choose) with:

- the output of `llm-upgrade-gate --version`, and your operating system
- the server and its version, such as vLLM 0.35.0
- the command you ran
- what you expected, and what happened

If a server's reply was misread, include the smallest made-up reply that shows it. If a verdict looks wrong, include the results table from `compare`, but not the example responses below it.

**Security problems:** do not open an issue. [Report them privately](https://github.com/NeuralSynth/llm-upgrade-gate/security/advisories/new) instead.

## Suggest a feature

Open an issue before writing code, so you don't spend time on something that won't fit. [PROJECT.md](PROJECT.md#out-of-scope) lists what is out of scope, such as speed verdicts, using another LLM as a judge, and managing servers.

## Set up

You need the latest stable [Rust](https://rustup.rs). You do not need a GPU, a model or a server.

```bash
git clone https://github.com/NeuralSynth/llm-upgrade-gate
cd llm-upgrade-gate
cargo test --locked
```

[ARCHITECTURE.md](ARCHITECTURE.md) explains how the code fits together.

## Before you open a pull request

Run the same checks as CI, which tests on Linux, Windows and macOS:

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- **Keep it small.** One change per pull request.
- **Add a test** for a bug fix or new behaviour, and make sure it fails without your change. The fake server in `tests/common/mod.rs` can send bad JSON, errors, delays and split streams.
- **Avoid new dependencies** where a few lines of code will do.
- **Update the docs** if behaviour changes.

## Rules that must not break

- Request bodies are sent byte for byte.
- Failed requests are saved, never retried.
- Tool calls are never executed.
- Data goes only to `--url`, and the API key is never printed. It is removed from everything saved, except that a key under 12 characters stays in normal replies, with a warning.
- Text from a model or server is cleaned before it is printed.
- Recordings made by earlier versions stay readable, or are refused with a clear message.
- `report_version` goes up if a field in the `--json` report is removed or changes meaning.

## Changing a check or the verdict

A small change here can cause false alarms. Along with the usual checks:

1. Run `cargo test --locked -- --nocapture compare` and put the simulation counts from before and after in your pull request.
2. If the test `published_demo_reports_still_match` fails, your change alters a published result. Explain why, then regenerate the report as shown in the [demo README](demo/README.md#check-the-results-without-a-gpu).

Do not loosen a simulation limit to make a test pass. The limits come from [PROJECT.md](PROJECT.md#r7-quality).

## Commit messages

Start with a type, then a short summary:

```
fix: handle tool calls without an index
```

Use `feat`, `fix`, `docs`, `test`, `refactor`, `ci` or `chore`.

## Making a release

For maintainers:

1. Update the version in `Cargo.toml` and `Cargo.lock`, and write `docs/releases/v<version>.md`.
2. Start the Release workflow by hand on `main`. This trial run builds the downloads but publishes nothing.
3. Push a signed tag, such as `v0.3.0`. The workflow then creates a draft release.
4. Check the draft's downloads, then publish it on GitHub.
5. Run `cargo publish --locked` from the tagged commit. A version on crates.io can never be deleted.

## License

By contributing, you agree that your work is licensed under [Apache-2.0](LICENSE).
