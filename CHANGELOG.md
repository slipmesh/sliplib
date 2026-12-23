# Changelog

All notable changes to this project will be documented in this file.

This project adheres to [Keep a Changelog](https://keepachangelog.com/en/1.0.0/)
and follows [Semantic Versioning](https://semver.org/).

## [0.45.0] - 2026-12-23

### Added ✨

- Mask a node's secrets in an error (#200)

### Build system 🛠️

- Update rust crate thiserror to v2.0.24 (main) (#199)

### Tests ✅

- Keep one test per break and pin what none caught (#198)

## [0.44.0] - 2026-12-22

### Breaking changes 💥

- Carry a peer's endpoint by family and its allowed ips in full (#196)

### Documentation 📚

- Name the talos generator slipmesh-talos (#193)
- Install slipmesh from a release tag (#195)

## [0.43.0] - 2026-12-22

### Breaking changes 💥

- Plan every node before any is written (#192)

### Build system 🛠️

- Update rust crate netlink-packet-amneziawg to v0.2.1 (main) (#190)

### CI/CD ⚙️

- Call the shared workflows from SvarogLab/.github v4.1.0 (#189)

## [0.42.1] - 2026-12-21

### Added ✨

- Give the ssh of a node as the command line asks (#187)

## [0.42.0] - 2026-12-21

### Added ✨

- Share what the platform tools need: one command line, masking by value, endpoint split (#185)

### Build system 🛠️

- Update pin-project-lite to 0.2.19 (#183)
- Update rust crate tokio to v1.55.0 (main) (#184)

## [0.41.0] - 2026-12-19

### Breaking changes 💥

- Share the metrics endpoint, the removal of old interfaces and the API timeouts (#178)
- Mint a junk size beside the other one a link holds (#179)
- Refuse host bits in learn and announce and mark bits outside the mask (#180)
- Take nodes of platform openwrt (#181)

## [0.40.0] - 2026-12-18

### Breaking changes 💥

- Drop the checks and public items nothing needs (#176)

### Fixed 🐛

- Take decoys removed from the config off the interface (#175)

## [0.39.0] - 2026-12-17

### Breaking changes 💥

- Drop a peer's routes once it has connected on another node (#173)

### Added ✨

- Put the uplink mark on every link's interface (#172)

## [0.38.0] - 2026-12-17

### Added ✨

- Carry a firewall mark on an awg interface and name the uplink mark annotation (#170)

## [0.37.0] - 2026-12-16

### Breaking changes 💥

- Add iBGP route reflector groups (#168)

### Build system 🛠️

- Update rust crate rand to 0.10.5 (main) (#162)
- Keep the dependency floors and update only the lock (#163)
- Update non-major (main) (#165)
- Update non-major (main) (#166)

### CI/CD ⚙️

- Update dtolnay/rust-toolchain digest to e3de266 (main) (#164)

## [0.36.1] - 2026-12-07

### Build system 🛠️

- Update rust crate kube to 5.3.0 (main) (#158)
- Update non-major (main) (#159)

### CI/CD ⚙️

- Move the shared workflows to v4.0.3 (#160)

## [0.36.0] - 2026-12-04

### Breaking changes 💥

- Return a typed error from serve (#151)
- Carry a node's loopbacks as Loopbacks in Addresses (#155)
- Return a typed error from run (#156)

### Tests ✅

- Build the signal tests on unix only (#153)
- Write the fixture's i1 as decoy tags (#154)

## [0.35.0] - 2026-12-04

### Breaking changes 💥

- Keep the default magic headers private (#149)
- Drop the retry without the 3.1 device switches (#148)
- Leave router-lo out of ospf_interfaces (#150)

### Documentation 📚

- Have the firewall template stub read uplink (#145)
- Drop the notes on awg daemons older than any node runs (#146)

## [0.34.0] - 2026-12-04

### Breaking changes 💥

- Carry the loopback interface and its addresses in the router config (#144)

## [0.33.0] - 2026-12-03

### Breaking changes 💥

- Carry the ospf timers and cost in the router config (#142)

### Documentation 📚

- Name the generated documents mesh, router and firewall (#141)

## [0.32.0] - 2026-12-02

### Breaking changes 💥

- Refuse an awg interface outside the interface prefix (#135)
- Drop the router's bypass and the pool route protocol (#136)
- Refuse every other format version alike (#137)
- Drop the endpoint annotation's name (#139)
- Let the daemon configs carry every value written out (#140)

## [0.31.0] - 2026-11-30

### Breaking changes 💥

- Let a route be on-link (#133)

### Documentation 📚

- Shorten the README (#132)

## [0.30.0] - 2026-11-29

### Breaking changes 💥

- Converge AmneziaWG interfaces and keep their tracked peers' routes (#130)

### Added ✨

- Apply an nftables ruleset through nft (#126)
- Share the helpers of the network namespace tests (#127)
- Manage links and their addresses, and look names up with a timeout (#128)
- Mint the obfuscation fields one obfuscation lacks, outside a network's files (#129)

### Build system 🛠️

- Update non-major (main) (#124)

## [0.29.0] - 2026-11-29

### Breaking changes 💥

- Carry the interface prefix of the links in the awg config (#123)

### Documentation 📚

- Convert a file with pools, leaving them and their route class to the roadwarriors operator (#122)

## [0.28.2] - 2026-11-28

### Build system 🛠️

- Update non-major (main) (#87)

### Fixed 🐛

- Read the link, route and address changes as they come (#120)

## [0.28.1] - 2026-11-27

### Added ✨

- Name the route table annotation of a class (#118)

## [0.28.0] - 2026-11-27

### Added ✨

- Subtract a set of networks from another, either family (#110)
- Serve a daemon's Prometheus endpoint, behind a metrics feature (#112)
- Manage kernel routes by protocol tag, behind a netlink feature (#111)
- Start an agent in the cluster and watch one object (#114)
- Print the cluster's mesh object with every node's endpoint (#115)

### Tests ✅

- Drop tests that repeat another test of the same line (#108)
- Gather the cases of one function into one table test (#109)
- Read every rendered value in a test of its rule and drop the golden files (#113)
- Drop the tests left undecided by the audit (#116)

## [0.27.0] - 2026-11-27

### Added ✨

- Write every dialed peer's keepalive, the default of its type included (#105)
- Write every obfuscation value of an amneziawg link, unset ones as sent (#106)

### Documentation 📚

- A node no template reaches gets the generator's reference (#104)

### Tests ✅

- Take AS numbers from the documentation range (#103)

## [0.26.0] - 2026-11-26

### Breaking changes 💥

- Read vars documents, values for templates (#101)

### Added ✨

- Write route classes as the format reads them (#100)

## [0.25.0] - 2026-11-26

### Breaking changes 💥

- Route classes gain a table and rules (#98)

## [0.24.1] - 2026-11-25

### Fixed 🐛

- Name a refusal's file once (#96)

## [0.24.0] - 2026-11-25

### Breaking changes 💥

- Lay the network and the groups from several documents (#93)
- Read the files with --in and write into --edit (#94)

## [0.23.0] - 2026-11-23

### Breaking changes 💥

- Write a file only into a directory that exists (#91)

## [0.22.0] - 2026-11-23

### Breaking changes 💥

- Read each type from its own text, with sliplib-yaml's own error (#88)
- Give the tools one implementation per shared job (#89)

## [0.21.0] - 2026-11-23

### Breaking changes 💥

- Take any loopback network a node_id fits, and refuse a node_id that does not fit (#77)
- Take an endpoint name as written and drop the MTU refusals that only changed a message (#79)
- Read the secrets from the model, not from a copy of them (#80)
- Leave the Talos settings, templates, metrics and the daemons' own keys to their platform's tools (#82)
- Compute the configs from the loader's network, not from a copy of it (#83)
- Name the mint hint once and drop what sliplib no longer needs (#84)

### Documentation 📚

- Close the follow-ups of the format documents (#75)
- Say where the generated nftables document stands in a patch file (#76)
- Cut the comments of the secrets change (#81)
- Cut sliplib's comments to what the names do not say (#85)

### Miscellaneous 🧹

- Remove the fuzz target of the config reader (#78)

## [0.20.0] - 2026-11-21

### Breaking changes 💥

- Compute a node's configs from one model of the network, from files of either version (#70)
- Read only files of format version 2 (#73)

### Added ✨

- Read the names, the blocks and the groups of format version 2 (#63)
- Read the network and the platform documents of format version 2 (#66)
- Read the files of format version 2 as a whole (#67)
- Check, mint, rekey and fmt a file of format version 2 (#71)

### Build system 🛠️

- Raise the minor version for a breaking change before 1.0 (#61)
- Update rust crate clap to 4.6.9 (main) (#68)
- Update rust crate nix to 0.32.0 (main) (#69)

### CI/CD ⚙️

- Move the shared workflows to v4.0.2 (#62)

### Tests ✅

- Send the test's SIGTERM through nix, not a kill process (#65)
- Pin on format version 2 what only version 1 pinned (#72)

## [0.19.0] - 2026-11-18

### Breaking changes 💥

- Give a peer its keepalive in the awg config (#59)

### Added ✨

- Warn about a link that loses data packets to random trailers (#58)

### Build system 🛠️

- Update non-major (main) (#45)

## [0.18.0] - 2026-11-18

### Breaking changes 💥

- Leave what a patch document holds to its platform's tool (#53)
- Return typed errors from sliplib-config and sliplib-mesh (#54)
- Leave the Talos documents to the Talos generator (#55)

### CI/CD ⚙️

- Open the release PR as the organisation's ci app (#50)

### Documentation 📚

- Describe the slipmesh.yaml format version 2 (#51)

### Tests ✅

- Pin what a version 1 file gives its nodes (#52)

## [0.17.0] - 2026-11-17

### Breaking changes 💥

- Take magic headers and tuning values as ranges (#47)
- Treat header protection as the interface's, not a peer's (#48)

### Miscellaneous 🧹

- Put breaking changes in a changelog section of their own (#46)

## [0.16.0] - 2026-11-15

### Breaking changes 💥

- Create and write the secrets and defaults of slipmesh.yaml (#42)

### Added ✨

- Add the rw commands and fmt (#43)

## [0.15.0] - 2026-11-15

### Added ✨

- Add the slipmesh tool, which checks slipmesh.yaml (#40)

### CI/CD ⚙️

- Call the shared workflows at slipmesh/.github@v3.2.2 (#38)

### Fixed 🐛

- Name the node whose key does not decode (#39)

## [0.14.0] - 2026-11-15

### Added ✨

- Compute a node's awg and router configs (#36)

## [0.13.0] - 2026-11-15

### Added ✨

- Read slipmesh.yaml (#34)

## [0.12.0] - 2026-11-11

### Added ✨

- Merge talos documents and annotate a KubeNodeConfig (#32)

### Tests ✅

- Tidy up fixtures (#31)

## [0.11.0] - 2026-11-10

### Added ✨

- Carry an mtu for each awg interface (#29)

## [0.10.0] - 2026-11-10

### Added ✨

- Add the patch format as sliplib-config (#27)

### Documentation 📚

- Say that sliplib-yaml writes a file back from its values (#26)

## [0.9.0] - 2026-11-10

### Breaking changes 💥

- Read and write through yaml_serde only (#24)

## [0.8.0] - 2026-11-10

### Breaking changes 💥

- Take the serde model from yaml-rt (#21)

### Added ✨

- Read a single-document file as a type (#22)

### Fixed 🐛

- Indent sequences in added values as a hand-written file does (#20)

## [0.7.0] - 2026-11-10

### Added ✨

- Read, patch and write multi-document yaml files (#18)

## [0.6.0] - 2026-11-09

### Added ✨

- Add cidr parsing and exclusion on ipnet's types (#16)

## [0.5.1] - 2026-11-09

### Fixed 🐛

- Log at info when rust_log is unset (#14)

## [0.5.0] - 2026-11-09

### Added ✨

- Put serve behind a default feature (#12)

## [0.4.0] - 2026-11-09

### Added ✨

- Run a daemon's work until sigterm through serve (#10)

## [0.3.0] - 2026-11-08

### Added ✨

- Add the tracing setup every daemon and tool shares (#8)

### CI/CD ⚙️

- Check licenses through slipmesh/.github@v3.1.0 (#7)

## [0.2.0] - 2026-11-08

### Added ✨

- Add a secret type for secrets that are not keys (#5)

## [0.1.0] - 2026-11-08

### Added ✨

- Add wireguard keys with a private key that never prints (#2)

### Miscellaneous 🧹

- Initial commit
