//! Datacenter addresses.
//!
//! The addresses of the production and test servers are compiled in so a
//! client can connect before it knows anything else; `help.getConfig`
//! replaces them as soon as it is answered.

use std::collections::BTreeMap;

use vdsgram_api::objects;
use vdsgram_api::types;

/// One address of a datacenter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DcAddress {
    pub ip: String,
    pub port: u16,
    pub ipv6: bool,
    /// The address only serves file downloads.
    pub media_only: bool,
    /// The secret of an obfuscated transport. The plain transports of this
    /// crate do not use it.
    pub secret: Option<Vec<u8>>,
}

impl DcAddress {
    fn v4(ip: &str) -> Self {
        DcAddress {
            ip: ip.to_string(),
            port: 443,
            ipv6: false,
            media_only: false,
            secret: None,
        }
    }

    fn v6(ip: &str) -> Self {
        DcAddress { ipv6: true, ..DcAddress::v4(ip) }
    }
}

/// The addresses of one datacenter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DcConfig {
    pub id: i32,
    pub addresses: Vec<DcAddress>,
}

impl DcConfig {
    /// The address to try first: IPv4 and not media only.
    pub fn primary(&self) -> Option<&DcAddress> {
        self.addresses
            .iter()
            .find(|a| !a.ipv6 && !a.media_only)
            .or_else(|| self.addresses.iter().find(|a| !a.media_only))
            .or_else(|| self.addresses.first())
    }
}

/// The compiled-in addresses, as in the reference client.
pub fn builtin_dcs(test_mode: bool) -> Vec<DcConfig> {
    let dc = |id: i32, addresses: Vec<DcAddress>| DcConfig { id, addresses };
    if test_mode {
        vec![
            dc(
                1,
                vec![
                    DcAddress::v4("149.154.175.40"),
                    DcAddress::v6("2001:b28:f23d:f001:0000:0000:0000:000e"),
                ],
            ),
            dc(
                2,
                vec![
                    DcAddress::v4("149.154.167.40"),
                    DcAddress::v6("2001:67c:4e8:f002:0000:0000:0000:000e"),
                ],
            ),
            dc(
                3,
                vec![
                    DcAddress::v4("149.154.175.117"),
                    DcAddress::v6("2001:b28:f23d:f003:0000:0000:0000:000e"),
                ],
            ),
        ]
    } else {
        vec![
            dc(
                1,
                vec![
                    DcAddress::v4("149.154.175.50"),
                    DcAddress::v6("2001:b28:f23d:f001:0000:0000:0000:000a"),
                ],
            ),
            dc(
                2,
                vec![
                    DcAddress::v4("149.154.167.51"),
                    DcAddress::v4("95.161.76.100"),
                    DcAddress::v6("2001:67c:4e8:f002:0000:0000:0000:000a"),
                ],
            ),
            dc(
                3,
                vec![
                    DcAddress::v4("149.154.175.100"),
                    DcAddress::v6("2001:b28:f23d:f003:0000:0000:0000:000a"),
                ],
            ),
            dc(
                4,
                vec![
                    DcAddress::v4("149.154.167.91"),
                    DcAddress::v6("2001:67c:4e8:f004:0000:0000:0000:000a"),
                ],
            ),
            dc(
                5,
                vec![
                    DcAddress::v4("149.154.171.5"),
                    DcAddress::v6("2001:b28:f23f:f005:0000:0000:0000:000a"),
                ],
            ),
        ]
    }
}

/// The datacenters of a `help.getConfig` answer.
///
/// CDN and TCP-only options are left out: they need transports this crate
/// does not implement.
pub fn dcs_from_config(config: &objects::Config) -> Vec<DcConfig> {
    let mut by_id: BTreeMap<i32, Vec<DcAddress>> = BTreeMap::new();
    for option in &config.dc_options {
        let types::DcOption::DcOption(option) = option;
        if option.cdn || option.tcpo_only || !(1..=65535).contains(&option.port) {
            continue;
        }
        by_id.entry(option.id).or_default().push(DcAddress {
            ip: option.ip_address.clone(),
            port: option.port as u16,
            ipv6: option.ipv6,
            media_only: option.media_only,
            secret: option.secret.clone(),
        });
    }
    by_id.into_iter().map(|(id, addresses)| DcConfig { id, addresses }).collect()
}

/// Looks a datacenter up by id.
pub fn find_dc<'a>(dcs: &'a [DcConfig], id: i32) -> Option<&'a DcConfig> {
    dcs.iter().find(|dc| dc.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_addresses_match_the_reference_client() {
        let dcs = builtin_dcs(false);
        let ids: Vec<i32> = dcs.iter().map(|dc| dc.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4, 5]);
        assert_eq!(dcs[0].primary().unwrap().ip, "149.154.175.50");
        assert_eq!(dcs[1].addresses[1].ip, "95.161.76.100");
        assert_eq!(dcs[4].primary().unwrap().ip, "149.154.171.5");
        for dc in &dcs {
            assert!(dc.primary().unwrap().port == 443);
            assert!(dc.addresses.iter().any(|a| a.ipv6));
        }
    }

    #[test]
    fn test_addresses_match_the_reference_client() {
        let dcs = builtin_dcs(true);
        let ids: Vec<i32> = dcs.iter().map(|dc| dc.id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert_eq!(dcs[0].primary().unwrap().ip, "149.154.175.40");
        assert_eq!(dcs[2].primary().unwrap().ip, "149.154.175.117");
    }

    #[test]
    fn config_options_are_grouped_and_filtered() {
        let option = |id: i32, ip: &str, port: i32, media_only: bool, cdn: bool, tcpo_only: bool| {
            types::DcOption::DcOption(objects::DcOption {
                ipv6: false,
                media_only,
                tcpo_only,
                cdn,
                r#static: false,
                this_port_only: false,
                id,
                ip_address: ip.to_string(),
                port,
                secret: None,
            })
        };
        let mut config = crate::tests::sample_config();
        config.dc_options = vec![
            option(2, "10.0.0.2", 443, false, false, false),
            option(1, "10.0.0.1", 443, false, false, false),
            option(1, "10.0.0.3", 443, true, false, false),
            option(1, "10.0.0.4", 443, false, true, false),
            option(1, "10.0.0.5", 443, false, false, true),
            option(3, "10.0.0.6", 0, false, false, false),
            option(2, "10.0.0.7", 8443, false, false, false),
        ];
        let dcs = dcs_from_config(&config);
        assert_eq!(dcs.len(), 2);
        assert_eq!(dcs[0].id, 1);
        assert_eq!(dcs[0].addresses.len(), 2);
        assert_eq!(dcs[0].primary().unwrap().ip, "10.0.0.1");
        assert_eq!(dcs[1].id, 2);
        assert_eq!(dcs[1].addresses.len(), 2);
        assert_eq!(find_dc(&dcs, 2).unwrap().addresses[1].port, 8443);
        assert!(find_dc(&dcs, 3).is_none());
    }
}
