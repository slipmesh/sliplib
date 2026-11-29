//! Links and their addresses, through the same client as the routes.

use crate::IpNet;
use crate::route::{Error, RtClient, request};
use futures::TryStreamExt;
use rtnetlink::packet_route::address::{AddressAttribute, AddressMessage};
use rtnetlink::packet_route::link::{InfoKind, LinkAttribute, LinkInfo};
use rtnetlink::{AddressMessageBuilder, LinkMessageBuilder};
use std::net::{Ipv4Addr, Ipv6Addr};

const ENODEV: i32 = -19;

impl RtClient {
    /// The index of the link named `name`, or `None` without one.
    pub async fn link_index(&self, name: &str) -> Result<Option<u32>, Error> {
        let _guard = self.lock.lock().await;
        self.link_index_unlocked(name).await
    }

    /// `ip link add <name> type <kind>` unless the link exists: its index, and whether it was
    /// created now.
    pub async fn ensure_link(&self, name: &str, kind: &str) -> Result<(u32, bool), Error> {
        let _guard = self.lock.lock().await;
        if let Some(index) = self.link_index_unlocked(name).await? {
            return Ok((index, false));
        }
        let message = LinkMessageBuilder::<()>::new_with_info_kind(InfoKind::from(kind))
            .name(name.to_owned())
            .build();
        self.handle
            .link()
            .add(message)
            .execute()
            .await
            .map_err(request(|| format!("create link {name:?} of type {kind:?}")))?;
        let index = self
            .link_index_unlocked(name)
            .await?
            .ok_or_else(|| Error::LinkGone(name.to_owned()))?;
        Ok((index, true))
    }

    /// Every link, as its name and index.
    pub async fn list_links(&self) -> Result<Vec<(String, u32)>, Error> {
        let _guard = self.lock.lock().await;
        Ok(self
            .links_unlocked()
            .await?
            .into_iter()
            .map(|(name, index, _)| (name, index))
            .collect())
    }

    /// Every link of the kind `kind`, the name `ip link add ... type <kind>` takes and `ip -d link
    /// show` prints, as its name and index.
    pub async fn list_links_by_kind(&self, kind: &str) -> Result<Vec<(String, u32)>, Error> {
        let _guard = self.lock.lock().await;
        Ok(self
            .links_unlocked()
            .await?
            .into_iter()
            .filter(|(_, _, of)| of.as_deref() == Some(kind))
            .map(|(name, index, _)| (name, index))
            .collect())
    }

    /// `ip link del <index>`.
    pub async fn delete_link(&self, index: u32) -> Result<(), Error> {
        let _guard = self.lock.lock().await;
        self.handle
            .link()
            .del(index)
            .execute()
            .await
            .map_err(request(|| format!("delete link {index}")))
    }

    /// `ip link set <index> up`.
    pub async fn set_up(&self, index: u32) -> Result<(), Error> {
        let _guard = self.lock.lock().await;
        let message = LinkMessageBuilder::<()>::default()
            .index(index)
            .up()
            .build();
        self.handle
            .link()
            .set(message)
            .execute()
            .await
            .map_err(request(|| format!("set link {index} up")))
    }

    /// `ip link set <index> mtu <mtu>`.
    pub async fn set_mtu(&self, index: u32, mtu: u32) -> Result<(), Error> {
        let _guard = self.lock.lock().await;
        let message = LinkMessageBuilder::<()>::default()
            .index(index)
            .mtu(mtu)
            .build();
        self.handle
            .link()
            .set(message)
            .execute()
            .await
            .map_err(request(|| format!("set the mtu of link {index} to {mtu}")))
    }

    /// `addresses` on link `index`, of either family, and no other: `ip addr replace` for each,
    /// and every other address removed. All at once, since an address left out is removed.
    pub async fn ensure_addresses(&self, index: u32, addresses: &[IpNet]) -> Result<(), Error> {
        let _guard = self.lock.lock().await;
        let held = self.addresses_unlocked(index).await?;
        for address in to_remove(&held, addresses) {
            self.handle
                .address()
                .del(address_message(index, address))
                .execute()
                .await
                .map_err(request(|| {
                    format!("remove address {address} from link {index}")
                }))?;
        }
        for address in addresses {
            self.handle
                .address()
                .add(index, address.addr(), address.prefix_len())
                .replace()
                .execute()
                .await
                .map_err(request(|| format!("add address {address} to link {index}")))?;
        }
        Ok(())
    }

    async fn link_index_unlocked(&self, name: &str) -> Result<Option<u32>, Error> {
        let mut links = self
            .handle
            .link()
            .get()
            .match_name(name.to_owned())
            .execute();
        match links.try_next().await {
            Ok(link) => Ok(link.map(|link| link.header.index)),
            Err(rtnetlink::Error::NetlinkError(ref e)) if e.raw_code() == ENODEV => Ok(None),
            Err(source) => Err(request(|| format!("look up link {name:?}"))(source)),
        }
    }

    /// Each link's name, index and kind, where it has one.
    pub(crate) async fn links_unlocked(&self) -> Result<Vec<(String, u32, Option<String>)>, Error> {
        let mut links = self.handle.link().get().execute();
        let mut out = Vec::new();
        while let Some(link) = links
            .try_next()
            .await
            .map_err(request(|| "list the links".to_owned()))?
        {
            let name = link
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    LinkAttribute::IfName(name) => Some(name.clone()),
                    _ => None,
                });
            let kind = link
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    LinkAttribute::LinkInfo(info) => info.iter().find_map(|info| match info {
                        LinkInfo::Kind(kind) => Some(kind.to_string()),
                        _ => None,
                    }),
                    _ => None,
                });
            if let Some(name) = name {
                out.push((name, link.header.index, kind));
            }
        }
        Ok(out)
    }

    async fn addresses_unlocked(&self, index: u32) -> Result<Vec<IpNet>, Error> {
        let mut messages = self
            .handle
            .address()
            .get()
            .set_link_index_filter(index)
            .execute();
        let mut out = Vec::new();
        while let Some(message) = messages
            .try_next()
            .await
            .map_err(request(|| format!("list the addresses of link {index}")))?
        {
            let prefix_len = message.header.prefix_len;
            for attribute in &message.attributes {
                if let AddressAttribute::Address(address) = attribute {
                    out.extend(IpNet::new(*address, prefix_len).ok());
                }
            }
        }
        Ok(out)
    }
}

/// Which of `held` to remove so that only `wanted` stays.
fn to_remove(held: &[IpNet], wanted: &[IpNet]) -> Vec<IpNet> {
    held.iter()
        .copied()
        .filter(|address| !wanted.contains(address))
        .collect()
}

/// `address` on link `index`. rtnetlink builds an address message for one family at a time.
fn address_message(index: u32, address: IpNet) -> AddressMessage {
    match address {
        IpNet::V4(net) => AddressMessageBuilder::<Ipv4Addr>::new()
            .index(index)
            .address(net.addr(), net.prefix_len())
            .build(),
        IpNet::V6(net) => AddressMessageBuilder::<Ipv6Addr>::new()
            .index(index)
            .address(net.addr(), net.prefix_len())
            .build(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_held_and_not_wanted_is_removed_and_no_other() {
        let net = |text: &str| -> IpNet { text.parse().unwrap() };
        let global = net("3fff::1/128");
        let link_local = net("fe80::1/64");
        let stale = net("fe80::dead/64");
        let also_stale = net("fe80::beef/64");
        let mut removed = to_remove(
            &[global, stale, link_local, also_stale],
            &[global, link_local],
        );
        removed.sort();
        assert_eq!(removed, vec![also_stale, stale]);
    }

    #[test]
    fn an_address_message_carries_the_family_and_link_of_either_kind() {
        use rtnetlink::packet_route::AddressFamily;
        for (address, family) in [
            ("192.0.2.0/24", AddressFamily::Inet),
            ("2001:db8::/32", AddressFamily::Inet6),
        ] {
            let address: IpNet = address.parse().unwrap();
            let message = address_message(7, address);
            assert_eq!(message.header.family, family, "{address}");
            assert_eq!(message.header.index, 7, "{address}");
            assert_eq!(message.header.prefix_len, address.prefix_len(), "{address}");
            assert!(
                message
                    .attributes
                    .contains(&AddressAttribute::Address(address.addr())),
                "{address}"
            );
        }
    }
}
