# sliplib

Rust crates shared by the slipmesh components: the Talos extension daemons and their config
generator, the RouterOS tool and the Kubernetes operators. With them comes [`slipmesh`](#slipmesh),
the command-line tool for `slipmesh.yaml` itself.

| crate | what it gives |
| --- | --- |
| [`sliplib-net`](net) | CIDR parsing and arithmetic on `ipnet`'s types, and the mesh MTU's floor and annotation |
| [`sliplib-fs`](fs) | Files written whole, and only when their text changes |
| [`sliplib-yaml`](yaml) | Multi-document YAML files read into values, edited and turned back into text |
| [`sliplib-runtime`](runtime) | Logging and shutdown set up the same way for every daemon and tool, and a daemon's Prometheus endpoint |
| [`sliplib-secrets`](secrets) | Secrets `Debug` never prints, secrets masked by value in output, and WireGuard keys: decoding, generation, the public key |
| [`sliplib-config`](config) | `slipmesh.yaml`, its schema and its loader, and what every platform's daemons share of their configs, with its checks |
| [`sliplib-mesh`](mesh) | A node's `awg` and `router` configs, computed from `slipmesh.yaml` |
| [`sliplib-kube`](kube) | The start every agent in a Kubernetes cluster shares, and a watch of one object |
| [`sliplib-tool`](tool) | The command line and the diff output every platform tool shares |
| [`sliplib-awg`](awg) | AmneziaWG interfaces converged through the kernel module, and the routes of their tracked peers kept by handshake |

The crates and the tool are one workspace with one version and one tag.

## `slipmesh`

`slipmesh` is the one tool that writes into the files of `slipmesh.yaml`; the tools that configure
a node only read them. It takes each file as plain text: a file kept encrypted is decrypted by
whatever runs the tool. It reads [format version 2](docs/slipmesh-yaml.md), in one file or
[several](docs/slipmesh-yaml.md#several-files).

```bash
slipmesh check --in mesh.yaml secrets.yaml talos.yaml
slipmesh mint --in mesh.yaml talos.yaml --edit secrets.yaml
slipmesh fmt mesh.yaml secrets.yaml talos.yaml
slipmesh manifest --in mesh.yaml > mesh-object.yaml
slipmesh rekey --node node-a --in mesh.yaml talos.yaml --edit secrets.yaml
```

`--in` takes several files and may be repeated. A command that writes reads the file of `--edit`
too and writes into it alone; one that is not there yet is created. It refuses a change to a value
another file holds and a write that moves the nodes or the links.

Writing rewrites the whole file in the YAML serializer's layout: comments outside block scalars,
documents that hold nothing, and the link between an anchor and its aliases are lost. Run
[`fmt`](#fmt) once on a hand-written file so that later writes change only their own lines.

### `check`

`check` reads the files as every tool reads them, computes every node's `awg` and `router` configs
and checks each the way its node would. It prints `<node>: ok`, or the first refusal of the node,
and exits 1 when anything was refused. Where nothing was refused, it prints a `warning:` line for
every link with `random_trailers` on that loses data packets; a warning leaves the exit code as it
is. The bodies of `platform`, `template`, `patch` and `vars` documents are checked by their
platform's tool, such as the Talos generator's `--check`.

### `mint`

`mint` creates, once, the `wireguard.private_key` of every node on a link and the unset fields
`jc`, `jmin`, `jmax`, `s1`, `s2` and `h1` to `h4` of every `amneziawg` link's `obfuscation`, and
writes `mesh-` as `mesh.interface_prefix` where it is unset. It prints each entry it wrote into,
never a value. It writes nothing when a node would then be refused, or when a link's headers leave
no room for a new one: narrow the ranges written for it or its type, or write all four headers.

`mint` never replaces a value. Deleting one gives that node or link a new identity on the next run,
and every peer of it a config that changes with it. The file holds private keys in the clear; keep
it where such files are kept.

### `fmt`

`fmt` rewrites each file it is given in the form every writing command leaves it in, and changes no
value. A file already in that form is not touched.

### `rekey`

`rekey --node <name>` gives one node a new `wireguard.private_key`. Every peer of the node dials it
by that key, so the config of each of them changes with it and has to reach its node in the same
pass. A node on no link is refused.

### `manifest`

`manifest` prints the cluster's `Mesh` object, cluster-scoped and called `mesh`: every node of the
network, with its `endpoint` as the files write it. The egress agent takes every endpoint out of its
lists. Apply its output whenever a node is added or its endpoint changes:

```yaml
apiVersion: slipmesh.net/v1alpha1
kind: Mesh
metadata:
  name: mesh
spec:
  nodes:
    node-a:
      endpoint:
        ipv4: 192.0.2.1
    node-c: {}
```

### Install

A release carries the tool built for Linux, statically linked, as `slipmesh-linux-amd64` and
`slipmesh-linux-arm64`, with their checksums in `SHA256SUMS`:

```bash
gh release download <tag> --repo slipmesh/sliplib --pattern slipmesh-linux-amd64 --pattern SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
install -D -m 0755 slipmesh-linux-amd64 "$HOME/.local/bin/slipmesh"
```

On arm64, `arm64` takes the place of `amd64`; the tags are listed on the Releases page. To build
the tool for the host instead:

```bash
cargo install --locked --git https://github.com/slipmesh/sliplib --tag <tag> slipmesh
```

## Using a crate

Depend on the crates you need by git tag; nothing is published to crates.io:

```toml
[dependencies]
sliplib-secrets = { git = "https://github.com/slipmesh/sliplib", tag = "v0.1.0" }
```

Each crate's types and functions are documented in its doc comments (`cargo doc --open`). What a
caller has to know besides:

### `sliplib-net`

CIDR on [`ipnet`](https://crates.io/crates/ipnet)'s types, re-exported so one version of `ipnet`
reaches every component: `parse`, `subtract`, `Family`, and `mtu`. Its features, each
Linux only:

- `netlink`: `route`, kernel routes by table and protocol tag, default routes and uplinks, links
  and their addresses, and a wake-up after any link, route or address change, read as it comes so
  that a burst is one wake. A route without a metric takes the kernel's default, 0 for IPv4 and
  1024 for IPv6;
- `dns`: `dns::lookup`, a host and port resolved with a timeout;
- `nft`: `nft::apply` and `nft::all_present`, through the `nft` binary;
- `testing`: `own_network_namespace()` and `ip(args)`, for tests that need a network namespace.

### `sliplib-fs`

`write_if_changed`, `replace_file` and `read_or_empty`: files written through a temporary one beside
them, so a reader sees the old text or the new one. A missing directory is refused.

### `sliplib-yaml`

Every read and edit of a YAML file, and the text to write back: `MultiDoc`, `read`, `merge`,
`from_value_at`, `Without` and `strict`, and `yaml_serde`'s `Value`, `Mapping`, `from_str`,
`from_value`, `to_string` and `to_value`. A YAML tag is refused. What the documents mean is the
caller's.

### `sliplib-config`

`slipmesh.yaml` and what every platform's daemons share of their configs: `v2` ([format version
2](docs/slipmesh-yaml.md), its loader and its documents), `awg`, `router`, `Obfuscation`, `Prefix`,
`Range`, `annotations`, and `mesh_object`, the `Mesh` object [`manifest`](#manifest) writes. With
the `kube` feature `mesh_object` is also the `Mesh` custom resource and its CRD; a binary that
enables `kube` also enables one `v1_*` feature of `k8s-openapi`.

### `sliplib-mesh`

A node's `awg` and `router` configs, computed from the files `sliplib-config` reads, for every tool
of every platform: `Mesh`, `render::node_configs`, `mtu::mesh_mtu`, `addressing` and
`warnings::warnings`. `mint`, behind the feature of that name, off by default, creates the secrets
the files lack; a tool that creates secrets builds with it.

### `sliplib-runtime`

`init_tracing()` logs to stdout by `RUST_LOG`, INFO where it is unset, with no timestamp or colour;
call it first in a daemon's `main`. `init_tool_tracing()` is the same to stderr, for a command-line
tool whose stdout is its output. `serve(name, shutdown_timeout, work)` runs a daemon until SIGTERM or
SIGINT; work still running `shutdown_timeout` later is dropped and `serve` fails, so keep it below
the sender's wait before SIGKILL:

```rust,no_run
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    sliplib_runtime::init_tracing();
    sliplib_runtime::serve("daemon", Duration::from_secs(5), async |shutdown| {
        tokio::select! {
            result = run() => result,
            () = shutdown.requested() => Ok(()),
        }
    })
    .await?;
    Ok(())
}

async fn run() -> anyhow::Result<()> {
    std::future::pending().await
}
```

`serve` is the default `serve` feature; a tool that only logs takes `default-features = false`.
With the `metrics` feature, on Linux, `metrics::serve` serves a daemon's `/metrics` from a closure
that gives its `Registry`; the address may be on no interface yet.

### `sliplib-kube`

For an agent that runs as a DaemonSet. `run(name, shutdown_timeout, timeouts, body)` runs `body`
under `sliplib_runtime::serve` with a client and the node's name from `NODE_NAME`, which the pod
gets through the Downward API:

```yaml
env:
  - name: NODE_NAME
    valueFrom:
      fieldRef:
        fieldPath: spec.nodeName
```

`watch_one(api, name, timeouts)` watches one object by name. The binary picks TLS and the
Kubernetes version: it depends on `kube` with its TLS feature and a crypto provider, `ring` or
`aws-lc-rs`, and on `k8s-openapi` with one version feature. rustls without a provider panics at
runtime. The `testing` feature gives `testing::FakeApi`, a Kubernetes API stand-in for an agent's
tests.

### `sliplib-awg`

Linux only, through the `amneziawg` kernel module of AmneziaWG 3.1 or later:
`genl::AwgClient::connect()`, `interface::ensure_interface`, `interface::delete_unnamed` and
`handshake::run`. `delete_unnamed` takes every `amneziawg` interface of its prefix as the caller's,
and `handshake::run` every route of its `protocol` number on a tracked interface, so each caller
needs a prefix and a number of its own.

### `sliplib-secrets`

`Secret` and `wireguard::PrivateKey` print `<redacted>` in `Debug`. `PrivateKey::generate`,
`public_key` and `decode_key` work on WireGuard's base64 keys; `==` compares keys as X25519 uses
them, so RouterOS's clamped form of a key equals the key.

`mask::Masker` takes every secret value a tool knows and replaces each occurrence in a text,
whatever field holds it: `mask` by `<redacted>`, `mask_pair` the two sides of a diff by
`<redacted>` where a value stands on both and by `<redacted, old>` or `<redacted, new>` where on
one. `AwgConfig::secrets` gives the values an `awg` config holds. The feature `test-support` adds
`wireguard::fixture_key`, a key made of a label, for the tests of a crate that depends on this one.

### `sliplib-tool`

`Spec` names a tool's platform and its command, and whether it reaches a node over ssh;
`command(cli, spec)` adds that command to `cli` (the tool's `clap::command!()`) as
`slipmesh-<platform> <command> --in <file>... [--node <node>]... [--user <user>] [--check]
[--diff]`, with `--user` only for a tool with ssh, and `targets` reads it back as `Targets`, or
`None` for another command of the tool.
Without `--node` the command takes every node of its platform (`Mesh::nodes_on`), a node named
twice once. `--check` writes nothing; `--diff` prints what changes, and with `--check` what would.

`Targets::ssh(node)` gives the `ssh::Ssh` that reaches a node as `ssh -o BatchMode=yes [-l
<user>] -- <node> [<command>]`: `~/.ssh/config` gives the host name, port, key and user, `--user`
the user over it. `run` passes its input on standard input, which the node runs itself when there
is no command, and gives back standard output. A failure carries the exit status and both
outputs, but for status 255 or a signal, which end ssh itself: its standard output may then be
data the node sent before it stopped. `masked(masker, error)` hides the secrets a node
printed back, in the error and its causes.

A tool implements `Tool`: `prepare` once for the files as a whole, whose result every `plan` and
`write` is given, `plan` for a node, reading and computing everything its write needs and writing
nothing, and `write` for a node. `run(targets,
platform, tool)` reads the files and the nodes the command takes, then goes in two passes: every
node planned, its diff printed under a `<node>:` line as soon as it is when `--diff` is set; then,
but for `--check`, every node written in turn, and each node's counts logged once it is done. An
error in the first pass writes nothing; one in the second stops it at that node. `finish` logs a
failure with every cause and gives the exit code 1. The diff goes to stdout, the counts and the
failure to stderr with `init_tool_tracing`. `main(cli, spec, tool)` is a tool's whole `main`:
`init_tool_tracing`, `command`, `run`, `finish`; a tool with a further subcommand of its own calls
them itself. `print_diff` colours a diff's lines by their first character.
`plan::diff(current, desired, key, unchanged)` plans one table: held rows matched by `key` are
updated unless `unchanged` says so, the others removed, and what is missing added in the order of
`desired`; a key desired twice takes its last value. The feature `test-support` adds
`test_support::TwoNodes`, the text of a network of `node-a` on `talos` and `node-b` on the tool's
platform, and `written`, a file of it in a directory of its own.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
# the tests that need a network namespace each; a user namespace cannot load `dummy`
sudo modprobe dummy
cargo test --tests --all-features --config "target.'cfg(target_os = \"linux\")'.runner = 'unshare -r'" -- --include-ignored
cargo deny --locked check licenses bans sources
```

CI runs the same on every pull request and push to `main`, for the x86-64 and arm64 musl targets.
Code style: [docs/CODESTYLE.md](docs/CODESTYLE.md).

Before a pull request, run mutation testing locally; only the network namespace tests catch the
mutants of `sliplib_net::route`, so give them a namespace:

```bash
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER='unshare -r' cargo mutants -- -- --include-ignored
```

The variable names the host's target triple. [`.cargo/mutants.toml`](.cargo/mutants.toml) lists
what it skips and why.

## Releasing

Releases come from `main` only. Run the Release PR workflow, with the version or empty to compute it
from the conventional commits since the last tag:

```bash
gh workflow run release-pr.yml -f version=v0.1.0
```

It opens `chore: release vX.Y.Z` with the workspace version moved and `CHANGELOG.md` regenerated.
Merging it builds `slipmesh-linux-{amd64,arm64}`, tags the commit and attaches them with a
`SHA256SUMS` and the notices to the GitHub Release. Consumers of the crates then move their tag.

## License

MIT OR Apache-2.0, at your option: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
The crates depend on `x25519-dalek` and `curve25519-dalek` (BSD-3-Clause): a binary built with them
carries their copyright notice.
