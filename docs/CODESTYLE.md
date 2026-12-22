# Code style

## Formatting and lints

- `cargo fmt` with [`rustfmt.toml`](../rustfmt.toml): edition 2024, Unix newlines, field-init and
  `?` shorthand.
- `cargo clippy --all-targets --all-features -- -D warnings` with [`clippy.toml`](../clippy.toml);
  a warning fails CI.
- Markdown follows [`.markdownlint-cli2.jsonc`](../.markdownlint-cli2.jsonc).

## Layout

- One crate per concern, in a directory with the short name (`secrets/`) and a package name with
  the `sliplib-` prefix (`sliplib-secrets`): a bare `secrets` would collide with crates of that
  name in a consumer's dependency graph.
- A crate holds only what more than one component needs, and only what no maintained crate already
  does. The logic of a single component stays in that component's repository; otherwise every fix
  to it is a release here before one there.
- `slipmesh/` is the one binary crate, named for its binary and without the prefix. It holds what
  only the tool does and exports nothing: what a second component needs moves into a library
  crate.
- Tests sit in a `#[cfg(test)] mod tests` at the end of the file they test; tests that run a
  binary sit in its crate's `tests/`.

## Naming

- Types and functions say what they are for, not how: `PrivateKey::public_key`, not
  `derive_x25519`.
- Tests are named for the behaviour they pin, as a sentence:
  `a_key_is_compared_clamped_and_other_text_as_written`.

## Error handling

- A public function returns a typed error of the crate's own, with `Display` and `source()`: no
  `anyhow` in a public signature, so the caller adds the context it knows.
- The one exception: `sliplib-tool`'s `Tool` methods and `run` return `anyhow::Result`, since a
  run's error is only logged, with its every cause, by `finish`.
- `unwrap`/`expect` only in tests.
- A type read from text has no `serde(flatten)`, `untagged` or internal `tag`: serde reads them
  through a buffer, and the refusal loses its key and line. Where one text holds several types'
  keys, each type is read from the text on its own: `sliplib_yaml::read` for a file,
  `Document::deserialize` for a document. A value put together in memory has no text. Merged
  patches are read part by part, each from its own text, before the parts are put together. A
  value laid from several texts, such as the network, is read whole, since one layer alone need not
  be valid: `sliplib_yaml::from_value_at` gives the path of the key it is refused at, and the
  refusal goes back to the text of the last layer that wrote it (`written_by`,
  `Document::line_at`). Writing through `flatten` loses nothing and stays allowed.
- `sliplib-yaml` refuses a YAML tag in what it reads, so no type takes one.

## Tests

- A test pins behaviour of this repository's code: not another crate's, not an error message's
  wording, nothing that holds by construction.
- `cargo mutants` leaves no viable mutant missed; what it may skip is listed with the reason in
  [`.cargo/mutants.toml`](../.cargo/mutants.toml).
- A parser of outside input written here, not one a dependency provides, gets a
  [`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) target that asserts a property, not only
  the absence of a panic. `slipmesh.yaml` is the network's own file, not outside input, and gets
  none.

## Comments

Code says what it does; a comment says only why it has to be that way - an external constraint or
a non-obvious consequence, including how an external component behaves. No history of how the code
got here, and no pointers to files or functions in other repositories.
