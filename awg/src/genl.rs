//! The kernel module's own generic netlink family, `amneziawg`, not mainline WireGuard's
//! `wireguard`: the raw `GetDevice` and `SetDevice`. Links, addresses and routes are
//! `sliplib_net::route`'s.

use crate::Error;
use futures::StreamExt;
use genetlink::GenetlinkHandle;
use netlink_packet_amneziawg::AmneziaWireguardRange;
use netlink_packet_amneziawg::{
    AmneziaWireguardAttribute, AmneziaWireguardCmd, AmneziaWireguardMessage,
};
use netlink_packet_core::{NLM_F_ACK, NLM_F_DUMP, NLM_F_REQUEST, NetlinkMessage, NetlinkPayload};
use netlink_packet_generic::GenlMessage;
use sliplib_config::Obfuscation;
use sliplib_secrets::wireguard::{KeyError, decode_key};

/// Appends `o` as the module gets it, `Obfuscation::as_sent`. `SetDevice` keeps what it holds for an
/// omitted attribute, so every value goes out, on a new interface and on one set before; the header
/// protection key alone is left out when unset, as the module has no way to take one off.
pub(crate) fn push_obfuscation_attrs(
    attrs: &mut Vec<AmneziaWireguardAttribute>,
    o: &Obfuscation,
) -> Result<(), KeyError> {
    use AmneziaWireguardAttribute as A;
    let o = o.as_sent();
    attrs.extend(o.jc.map(A::Jc));
    attrs.extend(o.jmin.map(A::Jmin));
    attrs.extend(o.jmax.map(A::Jmax));
    attrs.extend(o.s1.map(A::S1));
    attrs.extend(o.s2.map(A::S2));
    attrs.extend(o.s3.map(A::S3));
    attrs.extend(o.s4.map(A::S4));
    attrs.extend(o.h1.map(wire).map(A::H1));
    attrs.extend(o.h2.map(wire).map(A::H2));
    attrs.extend(o.h3.map(wire).map(A::H3));
    attrs.extend(o.h4.map(wire).map(A::H4));
    attrs.extend(o.i1.map(A::I1));
    attrs.extend(o.i2.map(A::I2));
    attrs.extend(o.i3.map(A::I3));
    attrs.extend(o.i4.map(A::I4));
    attrs.extend(o.i5.map(A::I5));
    if let Some(key) = &o.header_protection_key {
        attrs.push(A::HeaderProtectionKey(decode_key(key.expose())?));
    }
    attrs.extend(
        o.content_padding_addition
            .map(wire)
            .map(A::ContentPaddingAddition),
    );
    attrs.extend(o.rekey_after_time.map(wire).map(A::RekeyAfterTime));
    attrs.extend(o.rekey_timeout.map(wire).map(A::RekeyTimeout));
    attrs.extend(o.reject_after_time.map(wire).map(A::RejectAfterTime));
    attrs.extend(o.keepalive_timeout.map(wire).map(A::KeepaliveTimeout));
    attrs.extend(
        o.max_handshake_attempts
            .map(wire)
            .map(A::MaxHandshakeAttempts),
    );
    attrs.extend(o.random_trailers.map(A::RandomTrailers));
    attrs.extend(o.disable_cookies.map(A::DisableCookies));
    Ok(())
}

/// `range` as the module takes it.
pub(crate) fn wire<T: sliplib_config::End>(
    range: sliplib_config::Range<T>,
) -> AmneziaWireguardRange<T> {
    AmneziaWireguardRange {
        lo: range.lo(),
        hi: range.hi(),
    }
}

#[derive(Clone)]
pub struct AwgClient {
    handle: GenetlinkHandle,
}

impl AwgClient {
    /// Spawns the socket's connection on the current tokio runtime.
    pub fn connect() -> Result<Self, Error> {
        let (connection, handle, _) = genetlink::new_connection().map_err(Error::Connect)?;
        tokio::spawn(connection);
        Ok(Self { handle })
    }

    /// What the module holds of the interface `ifname`, its peers among it.
    pub(crate) async fn get_device(
        &mut self,
        ifname: &str,
    ) -> Result<Vec<AmneziaWireguardAttribute>, Error> {
        let command = || format!("GetDevice({ifname})");
        let msg = AmneziaWireguardMessage {
            cmd: AmneziaWireguardCmd::GetDevice,
            attributes: vec![AmneziaWireguardAttribute::IfName(ifname.to_string())],
        };
        let genlmsg: GenlMessage<AmneziaWireguardMessage> = GenlMessage::from_payload(msg);
        let mut nlmsg = NetlinkMessage::from(genlmsg);
        nlmsg.header.flags = NLM_F_REQUEST | NLM_F_DUMP;

        let mut res = self
            .handle
            .request(nlmsg)
            .await
            .map_err(|source| Error::Request {
                command: command(),
                source,
            })?;

        let mut attrs = Vec::new();
        while let Some(result) = res.next().await {
            let rx_packet = result.map_err(|source| Error::Reply {
                command: command(),
                source,
            })?;
            match rx_packet.payload {
                NetlinkPayload::InnerMessage(genlmsg) => attrs.extend(genlmsg.payload.attributes),
                NetlinkPayload::Error(e) => {
                    return Err(Error::Refused {
                        command: command(),
                        source: e.to_io(),
                    });
                }
                _ => {}
            }
        }
        Ok(attrs)
    }

    /// Sets `attributes` on the interface their `IfName` names; `command` names the call in its
    /// errors.
    pub(crate) async fn set_device(
        &mut self,
        command: &str,
        attributes: Vec<AmneziaWireguardAttribute>,
    ) -> Result<(), Error> {
        let msg = AmneziaWireguardMessage {
            cmd: AmneziaWireguardCmd::SetDevice,
            attributes,
        };
        let genlmsg: GenlMessage<AmneziaWireguardMessage> = GenlMessage::from_payload(msg);
        let mut nlmsg = NetlinkMessage::from(genlmsg);
        nlmsg.header.flags = NLM_F_REQUEST | NLM_F_ACK;

        let mut res = self
            .handle
            .request(nlmsg)
            .await
            .map_err(|source| Error::Request {
                command: command.to_owned(),
                source,
            })?;
        // This amneziawg kernel module doesn't always send a response despite NLM_F_ACK - an
        // empty stream is logged, not treated as failure.
        match res.next().await {
            Some(result) => {
                let rx_packet = result.map_err(|source| Error::Reply {
                    command: command.to_owned(),
                    source,
                })?;
                if let NetlinkPayload::Error(e) = rx_packet.payload {
                    // `code: None` is an ACK (RFC 3549) - only `Some` is a real NACK.
                    if e.code.is_some() {
                        return Err(Error::Refused {
                            command: command.to_owned(),
                            source: e.to_io(),
                        });
                    }
                }
            }
            None => tracing::debug!(
                "SetDevice got no response at all (expected an ack/nack, but proceeding)"
            ),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sliplib_secrets::wireguard::encode_key;

    fn push(o: &Obfuscation) -> Vec<AmneziaWireguardAttribute> {
        let mut attrs = Vec::new();
        push_obfuscation_attrs(&mut attrs, o).unwrap();
        attrs
    }

    /// An all-`None` `Obfuscation`, a plain link, still sends explicit attributes, since the
    /// module keeps what it holds for an omitted one. The headers are the WireGuard message types,
    /// not zero; the header protection key is left out.
    #[test]
    fn default_obfuscation_still_pushes_every_attribute_but_the_header_protection_key() {
        use AmneziaWireguardAttribute as A;
        let unset = AmneziaWireguardRange::default();
        assert_eq!(
            push(&Obfuscation::default()),
            [
                A::Jc(0),
                A::Jmin(0),
                A::Jmax(0),
                A::S1(0),
                A::S2(0),
                A::S3(0),
                A::S4(0),
                A::H1(AmneziaWireguardRange::from(1)),
                A::H2(AmneziaWireguardRange::from(2)),
                A::H3(AmneziaWireguardRange::from(3)),
                A::H4(AmneziaWireguardRange::from(4)),
                A::I1(String::new()),
                A::I2(String::new()),
                A::I3(String::new()),
                A::I4(String::new()),
                A::I5(String::new()),
                A::ContentPaddingAddition(unset),
                A::RekeyAfterTime(unset),
                A::RekeyTimeout(unset),
                A::RejectAfterTime(unset),
                A::KeepaliveTimeout(unset),
                A::MaxHandshakeAttempts(unset),
                A::RandomTrailers(false),
                A::DisableCookies(false),
            ]
        );
    }

    #[test]
    fn every_obfuscation_value_set_is_sent_as_it_is() {
        use AmneziaWireguardAttribute as A;
        let key = [7; 32];
        let o = Obfuscation {
            jc: Some(4),
            jmin: Some(40),
            jmax: Some(70),
            s1: Some(11),
            s2: Some(12),
            s3: Some(13),
            s4: Some(14),
            h1: range("5-9"),
            h3: range("12345"),
            h4: range("4000000000-4294967295"),
            i1: Some("<b 0x01>".into()),
            i2: Some("<b 0x02>".into()),
            i3: Some("<b 0x03>".into()),
            i4: Some("<b 0x04>".into()),
            i5: Some("<b 0x05>".into()),
            header_protection_key: Some(encode_key(&key).as_str().into()),
            content_padding_addition: range("0-128"),
            rekey_after_time: range("120"),
            rekey_timeout: range("5-7"),
            reject_after_time: range("200-220"),
            keepalive_timeout: range("12"),
            max_handshake_attempts: range("20-65535"),
            random_trailers: Some(true),
            disable_cookies: Some(true),
            ..Obfuscation::default()
        };
        assert_eq!(
            push(&o),
            [
                A::Jc(4),
                A::Jmin(40),
                A::Jmax(70),
                A::S1(11),
                A::S2(12),
                A::S3(13),
                A::S4(14),
                A::H1(AmneziaWireguardRange { lo: 5, hi: 9 }),
                // Left unset, h2 keeps its own default whatever the others are.
                A::H2(AmneziaWireguardRange::from(2)),
                A::H3(AmneziaWireguardRange::from(12345)),
                A::H4(AmneziaWireguardRange {
                    lo: 4_000_000_000,
                    hi: 4_294_967_295,
                }),
                A::I1("<b 0x01>".into()),
                A::I2("<b 0x02>".into()),
                A::I3("<b 0x03>".into()),
                A::I4("<b 0x04>".into()),
                A::I5("<b 0x05>".into()),
                A::HeaderProtectionKey(key),
                A::ContentPaddingAddition(AmneziaWireguardRange { lo: 0, hi: 128 }),
                A::RekeyAfterTime(AmneziaWireguardRange::from(120)),
                A::RekeyTimeout(AmneziaWireguardRange { lo: 5, hi: 7 }),
                A::RejectAfterTime(AmneziaWireguardRange { lo: 200, hi: 220 }),
                A::KeepaliveTimeout(AmneziaWireguardRange::from(12)),
                A::MaxHandshakeAttempts(AmneziaWireguardRange { lo: 20, hi: 65535 }),
                A::RandomTrailers(true),
                A::DisableCookies(true),
            ]
        );
    }

    fn range<T: sliplib_config::End>(text: &str) -> Option<sliplib_config::Range<T>> {
        Some(text.parse().unwrap())
    }
}
