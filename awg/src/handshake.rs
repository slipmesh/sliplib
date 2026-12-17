//! Handshake polling + kernel route management for "tracked" peers (config entries with an
//! explicit `allowed_ips` - see `config::PeerEntry`), on any number of interfaces:
//!
//! - Routes are tagged with the protocol the caller gives on add/delete, and the in-memory
//!   "what did I already install" tracking is *seeded from the kernel's own routes carrying that
//!   tag* at startup, not assumed empty - the caller may restart on every config change, so a
//!   route installed by a previous run and left behind must still be recognized as ours.
//! - The very first reconciliation pass runs immediately, not after waiting for the first 1Hz
//!   tick - a route that went stale while the process was down (crashed, or between the old and
//!   new instance across a config-driven restart) needs cleaning up as soon as the loop starts
//!   watching again, not up to a second later.
//!
//! The route's presence in the kernel is the observable "this peer is currently connected"
//! signal, visible via `talosctl get routes` with no code here at all.

use crate::Error;
use crate::genl::AwgClient;
use netlink_packet_amneziawg::AmneziaWireguardAttribute;
use sliplib_net::IpNet;
use sliplib_net::route::{MAIN_TABLE, Route, RtClient};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// One interface's worth of peers to track handshakes and routes for, built from the config and
/// the ifindex `interface::ensure_interface` left the interface with.
pub struct TrackedInterface {
    pub name: String,
    pub index: u32,
    /// public_key (base64) -> the peer, only for peers with an explicit `allowed_ips` in the
    /// config.
    pub peers: HashMap<String, TrackedPeer>,
}

/// A tracked peer: the routes it brings, and when it connected on another node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedPeer {
    pub allowed_ips: Vec<IpNet>,
    /// Unix seconds. Set, the peer's routes stay only while its handshake is later than this time:
    /// an earlier one belongs to a connection the peer has since left.
    pub elsewhere: Option<u64>,
}

/// A clock before 1970 reads as 0.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Everything one peer's `GetDevice` dump says that anything here reads: the handshake the route
/// tracking below decides on, and the byte counters a metrics endpoint reports. Deliberately not
/// `Endpoint`: a roaming client changes address whenever its network does, so as a metric label it
/// would mint a fresh time series on every reconnection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PeerStats {
    /// Unix seconds, `0` when the kernel has never reported a handshake for this peer.
    pub last_handshake: u64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// public_key (base64) -> that peer's stats.
pub(crate) fn merge_peer_attrs(attrs: &[AmneziaWireguardAttribute]) -> HashMap<String, PeerStats> {
    crate::dump::peers(attrs)
        .into_iter()
        .map(|(public_key, dumped)| (public_key, dumped.stats))
        .collect()
}

/// The dump itself: one `GetDevice` round trip, parsed by `merge_peer_attrs`.
pub async fn dump_peers(
    awg: &mut AwgClient,
    iface: &str,
) -> Result<HashMap<String, PeerStats>, Error> {
    Ok(merge_peer_attrs(&awg.get_device(iface).await?))
}

/// What the loop concluded on its last completed pass, for a reader of the loop's state to use
/// rather than re-derive it. Carries `taken_unix` because a snapshot that stopped being refreshed - a loop
/// wedged in netlink - stays plausible forever otherwise, and must not be served as fact.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReconcileSnapshot {
    pub taken_unix: u64,
    /// (interface name, peer public key) for every tracked peer the loop currently has routes
    /// installed for, with the peer's last handshake as of the last pass that could read it. `0`
    /// means this run has not read the interface yet: a route is only installed after a handshake.
    pub connected: HashMap<(String, String), u64>,
}

/// A peer counts as connected only when *every* one of its `allowed_ips` is installed - not when
/// its handshake merely looks fresh. The two differ whenever a route replace failed: that is logged
/// and skipped, the loop carries on, and a verdict derived from the handshake alone would claim a
/// route that isn't there.
fn snapshot_from(
    tracked: &[TrackedInterface],
    installed: &HashMap<u32, HashSet<IpNet>>,
    dumps: &HashMap<u32, HashMap<String, PeerStats>>,
    now: u64,
) -> ReconcileSnapshot {
    let mut connected = HashMap::new();
    for iface in tracked {
        let entry = installed.get(&iface.index);
        for (public_key, peer) in &iface.peers {
            let all_installed = !peer.allowed_ips.is_empty()
                && peer
                    .allowed_ips
                    .iter()
                    .all(|cidr| entry.is_some_and(|e| e.contains(cidr)));
            if all_installed {
                let handshake = dumps
                    .get(&iface.index)
                    .and_then(|dump| dump.get(public_key))
                    .map_or(0, |stats| stats.last_handshake);
                connected.insert((iface.name.clone(), public_key.clone()), handshake);
            }
        }
    }
    ReconcileSnapshot {
        taken_unix: now,
        connected,
    }
}

async fn reconcile_pass(
    rt: &RtClient,
    awg: &mut AwgClient,
    tracked: &[TrackedInterface],
    protocol: u8,
    installed: &mut HashMap<u32, HashSet<IpNet>>,
    dumps: &mut HashMap<u32, HashMap<String, PeerStats>>,
) {
    let now = now_unix();
    for iface in tracked {
        let peers = match dump_peers(awg, &iface.name).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(iface = iface.name, error = %e, "failed to read handshake state");
                continue;
            }
        };

        let entry = installed.entry(iface.index).or_default();
        let plan = route_plan(iface, &peers, entry, now);
        dumps.insert(iface.index, peers);
        for cidr in plan.add {
            if let Err(e) = rt.route_replace(&route(iface.index, cidr, protocol)).await {
                tracing::warn!(iface = iface.name, %cidr, error = %e, "failed to install route");
                continue;
            }
            entry.insert(cidr);
        }
        for cidr in plan.remove {
            if let Err(e) = rt.route_del(&route(iface.index, cidr, protocol)).await {
                tracing::warn!(iface = iface.name, %cidr, error = %e, "failed to remove stale route");
                continue;
            }
            entry.remove(&cidr);
        }
    }
}

/// `cidr` on link `index`, tagged `protocol`, in the main table.
fn route(index: u32, cidr: IpNet, protocol: u8) -> Route {
    Route {
        destination: cidr,
        table: MAIN_TABLE,
        protocol,
        gateway: None,
        oif: Some(index),
        metric: None,
        onlink: false,
    }
}

/// The destinations of `routes` that leave through link `index`.
fn installed_on(routes: &[Route], index: u32) -> HashSet<IpNet> {
    routes
        .iter()
        .filter(|route| route.oif == Some(index))
        .map(|route| route.destination)
        .collect()
}

/// Seconds after its last handshake that a tracked peer's routes go.
const STALE_SECS: u64 = 180;

fn is_fresh(stats: &PeerStats, now: u64) -> bool {
    stats.last_handshake > 0 && now.saturating_sub(stats.last_handshake) < STALE_SECS
}

/// Fresh, and later than the peer's connection elsewhere, if it has one.
fn keeps_routes(peer: &TrackedPeer, stats: &PeerStats, now: u64) -> bool {
    is_fresh(stats, now)
        && peer
            .elsewhere
            .is_none_or(|elsewhere| stats.last_handshake > elsewhere)
}

/// What a pass changes: the routes of peers that keep theirs it does not hold, and every other it
/// holds.
#[derive(Debug, PartialEq, Eq)]
struct RoutePlan {
    add: BTreeSet<IpNet>,
    remove: BTreeSet<IpNet>,
}

fn route_plan(
    iface: &TrackedInterface,
    dump: &HashMap<String, PeerStats>,
    installed: &HashSet<IpNet>,
    now: u64,
) -> RoutePlan {
    let fresh: HashSet<&IpNet> = iface
        .peers
        .iter()
        .filter(|(public_key, peer)| {
            dump.get(*public_key)
                .is_some_and(|stats| keeps_routes(peer, stats, now))
        })
        .flat_map(|(_, peer)| &peer.allowed_ips)
        .collect();
    RoutePlan {
        add: fresh
            .iter()
            .filter(|cidr| !installed.contains(**cidr))
            .map(|cidr| **cidr)
            .collect(),
        remove: installed
            .iter()
            .filter(|cidr| !fresh.contains(cidr))
            .cloned()
            .collect(),
    }
}

/// Runs forever, at 1Hz. The first pass runs as part of the loop's first iteration - `tokio::time
/// ::interval`'s first `tick()` completes immediately, not after a full period - so route state is
/// actualized right away, not up to a second after startup. Seeds `installed` from the kernel's own
/// `protocol`-tagged routes before that first pass, retrying the listing every second until it
/// succeeds, so a route left behind by an earlier run is recognized as ours from the very first
/// reconciliation.
///
/// Publishes a `ReconcileSnapshot` after every pass. A `watch` send never awaits and never blocks
/// on a reader, so nothing a reader does can hold up reconciliation; a receiver that has gone away
/// makes `send` return an error that is deliberately ignored - the loop's job does not depend on
/// anyone listening.
pub async fn run(
    rt: RtClient,
    mut awg: AwgClient,
    tracked: Vec<TrackedInterface>,
    protocol: u8,
    verdict: tokio::sync::watch::Sender<ReconcileSnapshot>,
) -> ! {
    // Without the kernel's routes a left-behind one is neither held nor removed, so no pass runs
    // until they are read.
    let routes = loop {
        match rt.routes(MAIN_TABLE, protocol).await {
            Ok(routes) => break routes,
            Err(e) => {
                tracing::warn!(error = %e, "failed to read existing routes at startup - retrying");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    let mut installed: HashMap<u32, HashSet<IpNet>> = tracked
        .iter()
        .map(|iface| (iface.index, installed_on(&routes, iface.index)))
        .collect();

    let mut dumps = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tick.tick().await;
        reconcile_pass(
            &rt,
            &mut awg,
            &tracked,
            protocol,
            &mut installed,
            &mut dumps,
        )
        .await;
        let _ = verdict.send(snapshot_from(&tracked, &installed, &dumps, now_unix()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netlink_packet_amneziawg::{
        AmneziaWireguardPeer, AmneziaWireguardPeerAttribute, AmneziaWireguardTimeSpec,
    };
    use sliplib_secrets::wireguard::encode_key;

    const KEY: [u8; 32] = [7u8; 32];

    fn key_b64() -> String {
        encode_key(&KEY)
    }

    fn handshake_at(seconds: i64) -> AmneziaWireguardPeerAttribute {
        AmneziaWireguardPeerAttribute::LastHandshake(AmneziaWireguardTimeSpec {
            seconds,
            nano_seconds: 0,
        })
    }

    #[test]
    fn a_peer_reads_its_handshake_and_counters_a_negative_time_as_never_and_none_without_a_key() {
        // Each piece in a message of its own, as the kernel splits a peer whose AllowedIPs do not
        // fit one, resuming it with just the public key again.
        let peers = |pieces: Vec<Vec<AmneziaWireguardPeerAttribute>>| {
            pieces
                .into_iter()
                .map(|piece| AmneziaWireguardAttribute::Peers(vec![AmneziaWireguardPeer(piece)]))
                .collect::<Vec<_>>()
        };
        let stats = |last_handshake, rx_bytes, tx_bytes| PeerStats {
            last_handshake,
            rx_bytes,
            tx_bytes,
        };
        for (attrs, read) in [
            (
                vec![
                    vec![
                        AmneziaWireguardPeerAttribute::PublicKey(KEY),
                        handshake_at(1_700_000_000),
                        AmneziaWireguardPeerAttribute::RxBytes(4096),
                        AmneziaWireguardPeerAttribute::TxBytes(2048),
                    ],
                    vec![AmneziaWireguardPeerAttribute::PublicKey(KEY)],
                ],
                Some(stats(1_700_000_000, 4096, 2048)),
            ),
            (
                vec![vec![
                    AmneziaWireguardPeerAttribute::PublicKey(KEY),
                    handshake_at(-1),
                ]],
                Some(stats(0, 0, 0)),
            ),
            (vec![vec![AmneziaWireguardPeerAttribute::RxBytes(1)]], None),
        ] {
            let merged = merge_peer_attrs(&peers(attrs));
            assert_eq!(merged.get(&key_b64()), read.as_ref());
            assert_eq!(merged.len(), usize::from(read.is_some()));
        }
    }

    fn tracked(index: u32, peers: &[(&str, &[&str])]) -> TrackedInterface {
        TrackedInterface {
            name: format!("iface{index}"),
            index,
            peers: peers
                .iter()
                .map(|(k, cidrs)| {
                    (
                        (*k).to_string(),
                        TrackedPeer {
                            allowed_ips: cidrs.iter().map(|c| c.parse().unwrap()).collect(),
                            elsewhere: None,
                        },
                    )
                })
                .collect(),
        }
    }

    fn installed(index: u32, cidrs: &[&str]) -> HashMap<u32, HashSet<IpNet>> {
        HashMap::from([(index, cidrs.iter().map(|c| c.parse().unwrap()).collect())])
    }

    #[test]
    fn a_link_starts_with_the_routes_that_leave_through_it_and_no_other() {
        let on = |destination: &str, oif| Route {
            oif: Some(oif),
            ..route(0, destination.parse().unwrap(), 200)
        };
        let routes = [
            on("203.0.113.1/32", 4),
            on("203.0.113.2/32", 5),
            on("203.0.113.3/32", 4),
        ];
        assert_eq!(
            installed_on(&routes, 4),
            HashSet::from(["203.0.113.1/32", "203.0.113.3/32"].map(|c| c.parse().unwrap()))
        );
    }

    #[test]
    fn a_peer_is_connected_only_with_every_one_of_its_routes_installed() {
        let both: &[&str] = &["203.0.113.1/32", "203.0.113.2/32"];
        for (allowed, installed, connected) in [
            (both, installed(4, both), true),
            // What a failed route replace looks like: the pass logged it and carried on.
            (both, installed(4, &["203.0.113.1/32"]), false),
            (&["203.0.113.1/32"][..], HashMap::new(), false),
            // `all()` over nothing is true: a peer with nothing to install is not connected.
            (&[][..], installed(4, &["203.0.113.1/32"]), false),
        ] {
            let snap = snapshot_from(
                &[tracked(4, &[("peer-a", allowed)])],
                &installed,
                &HashMap::new(),
                1_700_000_000,
            );
            assert_eq!(snap.taken_unix, 1_700_000_000);
            assert_eq!(
                snap.connected
                    .contains_key(&("iface4".to_string(), "peer-a".to_string())),
                connected,
                "{allowed:?}"
            );
            assert!(connected || snap.connected.is_empty(), "{allowed:?}");
        }
    }

    #[test]
    fn a_connected_peer_comes_with_the_last_handshake_of_the_pass_and_none_as_zero() {
        let routes: &[&str] = &["203.0.113.1/32"];
        let iface = tracked(4, &[("peer-a", routes), ("peer-b", &["203.0.113.2/32"])]);
        let installed = installed(4, &["203.0.113.1/32", "203.0.113.2/32"]);
        let dumps = HashMap::from([(
            4,
            HashMap::from([("peer-a".to_string(), handshake_secs_ago(1_700_000_000, 7))]),
        )]);
        let snap = snapshot_from(&[iface], &installed, &dumps, 1_700_000_000);
        assert_eq!(
            snap.connected,
            HashMap::from([
                (("iface4".to_string(), "peer-a".to_string()), 1_699_999_993),
                (("iface4".to_string(), "peer-b".to_string()), 0),
            ])
        );
    }

    fn handshake_secs_ago(now: u64, ago: u64) -> PeerStats {
        PeerStats {
            last_handshake: now - ago,
            ..PeerStats::default()
        }
    }

    #[test]
    fn a_peer_is_fresh_for_stale_secs_after_its_handshake_and_never_without_one() {
        let now = 1_700_000_000;
        assert!(!is_fresh(&PeerStats::default(), now));
        assert!(!is_fresh(&PeerStats::default(), 100));
        assert!(is_fresh(&handshake_secs_ago(now, 179), now));
        assert!(!is_fresh(&handshake_secs_ago(now, 180), now));
    }

    #[test]
    fn a_pass_adds_the_routes_of_fresh_peers_it_lacks_and_removes_every_other_it_holds() {
        let now = 1_700_000_000;
        let iface = tracked(
            4,
            &[
                ("fresh", &["203.0.113.1/32", "203.0.113.2/32"]),
                ("stale", &["203.0.113.3/32"]),
                ("undumped", &["203.0.113.4/32"]),
            ],
        );
        let dump = HashMap::from([
            ("fresh".to_string(), handshake_secs_ago(now, 10)),
            ("stale".to_string(), handshake_secs_ago(now, 600)),
        ]);
        let held: HashSet<IpNet> = [
            "203.0.113.1/32",
            "203.0.113.3/32",
            "203.0.113.4/32",
            "198.51.100.1/32",
        ]
        .map(|cidr| cidr.parse().unwrap())
        .into();
        let set = |cidrs: &[&str]| cidrs.iter().map(|c| c.parse().unwrap()).collect();
        assert_eq!(
            route_plan(&iface, &dump, &held, now),
            RoutePlan {
                add: set(&["203.0.113.2/32"]),
                remove: set(&["198.51.100.1/32", "203.0.113.3/32", "203.0.113.4/32"]),
            }
        );
    }

    #[test]
    fn a_peer_connected_elsewhere_keeps_its_routes_only_while_its_handshake_is_later() {
        let now = 1_700_000_000;
        let mut iface = tracked(4, &[("peer-a", &["203.0.113.1/32"])]);
        let held: HashSet<IpNet> = ["203.0.113.1/32".parse().unwrap()].into();
        let dump = HashMap::from([("peer-a".to_string(), handshake_secs_ago(now, 30))]);
        for (elsewhere, kept) in [
            (None, true),
            (Some(now - 31), true),
            // The same second is not later.
            (Some(now - 30), false),
            (Some(now - 29), false),
            (Some(now), false),
        ] {
            iface.peers.get_mut("peer-a").unwrap().elsewhere = elsewhere;
            let plan = route_plan(&iface, &dump, &held, now);
            assert_eq!(plan.remove.is_empty(), kept, "{elsewhere:?}");
        }
        // And such a peer is not given a route it lacks, however fresh its handshake.
        iface.peers.get_mut("peer-a").unwrap().elsewhere = Some(now);
        assert!(
            route_plan(&iface, &dump, &HashSet::new(), now)
                .add
                .is_empty()
        );
    }
}
