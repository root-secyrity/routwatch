//! Both sides of a pending write, computed before the user confirms.
//!
//! Pure: no I/O and no clock, so the confirm modal can show what will change
//! and what will drop out without touching the router again.

use crate::model::Snapshot;
use crate::router::bands;
use crate::write::WriteIntent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preflight {
    pub rows: Vec<(String, String)>,
    pub warning: Option<String>,
}

/// `B1-B3,B5` or `none`: a run of three or more consecutive bands is one range.
pub fn bands_list(bands: &[u8]) -> String {
    if bands.is_empty() {
        "none".to_string()
    } else {
        bands_ranges(bands).join(",")
    }
}

/// The bands as `B<n>` tokens, a run of three or more consecutive ones as
/// `B<first>-B<last>`, so a full mask reads `B1-B63` and fits a review row.
pub fn bands_ranges(bands: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bands.len() {
        let mut j = i;
        while j + 1 < bands.len() && bands[j + 1] == bands[j].saturating_add(1) {
            j += 1;
        }
        if j - i >= 2 {
            out.push(format!("B{}-B{}", bands[i], bands[j]));
        } else {
            out.extend(bands[i..=j].iter().map(|b| format!("B{b}")));
        }
        i = j + 1;
    }
    out
}

/// The LTE bands the router reports right now. Empty when the firmware never
/// answered `net/net-mode` - never guessed from the checkboxes.
pub fn current_bands(snap: Option<&Snapshot>) -> Vec<u8> {
    snap.and_then(|s| s.net_mode.lte_band.as_deref())
        .and_then(bands::from_hex)
        .map(bands::bands_from_mask)
        .unwrap_or_default()
}

pub fn for_intent(intent: &WriteIntent, snap: Option<&Snapshot>) -> Preflight {
    match intent {
        WriteIntent::ApplyBands {
            bands: target,
            mode,
            option,
            ..
        } => {
            let mut rows = vec![
                ("bands now".to_string(), bands_list(&current_bands(snap))),
                ("bands after".to_string(), bands_list(target)),
                (
                    "mode".to_string(),
                    crate::router::bands::mode_name(mode).to_string(),
                ),
            ];
            // The NR option is sent with 5G NR alone, so the row shows only then.
            if let Some(o) = option {
                rows.push((
                    "NR option".to_string(),
                    crate::router::bands::option_name(o),
                ));
            }
            if let Some(s) = snap {
                rows.push((
                    "signal now".to_string(),
                    match s.signal.rsrp_dbm {
                        Some(rsrp) => format!("{rsrp:.0} dBm · {}", s.connection.net_type),
                        None => format!("not reported · {}", s.connection.net_type),
                    },
                ));
                rows.push((
                    "clients".to_string(),
                    format!("{} associated", s.wifi_count_text()),
                ));
            }
            Preflight {
                rows,
                warning: Some("applying bands restarts the radio: 10–30 s offline".to_string()),
            }
        }
        WriteIntent::SetDns { primary, secondary } => {
            let mut rows = vec![
                ("DNS now".to_string(), dns_now(snap)),
                ("DNS after".to_string(), format!("{primary} / {secondary}")),
            ];
            push_dns_support(&mut rows, snap);
            Preflight {
                rows,
                warning: Some(
                    "DNS does not restart the radio; the next poll verifies it".to_string(),
                ),
            }
        }
        WriteIntent::ResetDns => {
            let mut rows = vec![
                ("DNS now".to_string(), dns_now(snap)),
                (
                    "DNS after".to_string(),
                    snap.and_then(|s| s.dns.as_ref())
                        .and_then(|d| d.lan_ip.clone())
                        .map(|lan| format!("router as resolver ({lan})"))
                        .unwrap_or_else(|| "router as resolver".to_string()),
                ),
            ];
            push_dns_support(&mut rows, snap);
            Preflight {
                rows,
                warning: Some("DNS does not restart the radio".to_string()),
            }
        }
        WriteIntent::SetWifi { index, on, last_on } => Preflight {
            rows: vec![
                ("radio".to_string(), format!("radio {index}")),
                (
                    "after".to_string(),
                    if *on { "on" } else { "off" }.to_string(),
                ),
            ],
            warning: Some(if *last_on {
                "this is the only radio on: every Wi-Fi client drops until it is back on (Ethernet stays up)"
                    .to_string()
            } else {
                "the radio restarts: its Wi-Fi clients drop for a few seconds".to_string()
            }),
        },
        WriteIntent::RenewIp => Preflight {
            rows: vec![
                (
                    "wan ip now".to_string(),
                    snap.and_then(|s| s.device.wan_ip.clone())
                        .unwrap_or_else(|| "not reported".to_string()),
                ),
                ("connection".to_string(), connection_line(snap)),
            ],
            warning: Some(
                "the data connection drops for a few seconds and the ISP may hand back the same address"
                    .to_string(),
            ),
        },
    }
}

/// The cell the address will come back on, so a change of cell is visible before
/// the confirm: an address that returns on another cell is a different path.
fn connection_line(snap: Option<&Snapshot>) -> String {
    let Some(s) = snap else {
        return "no snapshot read yet".to_string();
    };
    let mut parts = vec![s.connection.net_type.clone()];
    if s.connection.endc {
        parts.push("ENDC on".to_string());
    }
    if let Some(band) = &s.signal.band {
        parts.push(band.clone());
    }
    if let Some(pci) = s.signal.pci {
        parts.push(format!("pci {pci}"));
    }
    parts.join(" · ")
}

/// The confirm modal must not look like a write that can work when the firmware
/// says it has no such setting: the router would answer OK and drop the DNS fields.
fn push_dns_support(rows: &mut Vec<(String, String)>, snap: Option<&Snapshot>) {
    let hidden = snap.and_then(|s| s.dns.as_ref()).and_then(|d| d.editable) == Some(false);
    if hidden {
        rows.push((
            "support".to_string(),
            "not on this firmware (dhcpsdns_display=0)".to_string(),
        ));
    }
}

fn dns_now(snap: Option<&Snapshot>) -> String {
    match snap.and_then(|s| s.dns.as_ref()) {
        Some(d) if !d.is_manual() => match &d.lan_ip {
            Some(lan) => format!("router as resolver ({lan})"),
            None => "router as resolver".to_string(),
        },
        Some(d) => format!(
            "{} / {}",
            d.primary.clone().unwrap_or_else(|| "?".into()),
            d.secondary.clone().unwrap_or_else(|| "?".into())
        ),
        None => "not reported".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent() -> WriteIntent {
        WriteIntent::ApplyBands {
            mode: "00".into(),
            bands: vec![1, 3, 5],
            mask: "0".into(),
            option: None,
        }
    }

    #[test]
    fn bands_list_writes_runs_as_ranges() {
        assert_eq!(bands_list(&[1, 2, 3, 5, 7, 8, 20]), "B1-B3,B5,B7,B8,B20");
        let all: Vec<u8> = (1..=63).collect();
        assert_eq!(bands_list(&all), "B1-B63");
        assert_eq!(bands_list(&[]), "none");
    }

    #[test]
    fn preflight_warns_when_the_last_radio_goes_off() {
        let last = WriteIntent::SetWifi {
            index: "0".into(),
            on: false,
            last_on: true,
        };
        let w = for_intent(&last, None).warning.expect("a warning");
        assert!(w.contains("every Wi-Fi client drops"), "{w}");
        let other = WriteIntent::SetWifi {
            index: "0".into(),
            on: false,
            last_on: false,
        };
        let w = for_intent(&other, None).warning.expect("a warning");
        assert!(!w.contains("every Wi-Fi client"), "{w}");
    }

    #[test]
    fn the_preflight_names_both_sides_of_a_band_change() {
        let p = for_intent(&intent(), None);
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "bands after" && v == "B1,B3,B5"));
        assert!(p.rows.iter().any(|(k, _)| k == "bands now"));
    }

    #[test]
    fn the_preflight_never_hides_the_radio_restart() {
        let p = for_intent(&intent(), None);
        assert!(p.warning.unwrap_or_default().contains("offline"));
    }

    #[test]
    fn the_preflight_names_the_router_as_resolver_instead_of_automatic() {
        let snap = Snapshot {
            dns: Some(crate::model::DnsInfo {
                status: Some("1".into()),
                primary: Some("192.168.8.1".into()),
                secondary: Some("192.168.8.1".into()),
                lan_ip: Some("192.168.8.1".into()),
                editable: Some(false),
            }),
            quota: None,
            ..Snapshot::default()
        };
        let p = for_intent(
            &WriteIntent::SetDns {
                primary: "1.1.1.1".into(),
                secondary: "1.0.0.1".into(),
            },
            Some(&snap),
        );
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "DNS now" && v == "router as resolver (192.168.8.1)"));
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "DNS after" && v == "1.1.1.1 / 1.0.0.1"));

        let reset = for_intent(&WriteIntent::ResetDns, Some(&snap));
        assert!(reset
            .rows
            .iter()
            .any(|(k, v)| k == "DNS after" && v == "router as resolver (192.168.8.1)"));
        assert!(!reset.rows.iter().any(|(_, v)| v.contains("automatic")));
    }

    /// A confirm modal that lists the change without saying the firmware has no such
    /// setting asks the user to approve a write the router will silently drop.
    #[test]
    fn the_confirm_names_a_firmware_without_the_dns_row() {
        let dns = |editable: Option<bool>| Snapshot {
            dns: Some(crate::model::DnsInfo {
                status: Some("1".into()),
                primary: Some("192.168.8.1".into()),
                secondary: Some("192.168.8.1".into()),
                lan_ip: Some("192.168.8.1".into()),
                editable,
            }),
            quota: None,
            ..Snapshot::default()
        };
        let set = WriteIntent::SetDns {
            primary: "1.1.1.1".into(),
            secondary: "1.0.0.1".into(),
        };
        let hidden = dns(Some(false));
        for intent in [set.clone(), WriteIntent::ResetDns] {
            let p = for_intent(&intent, Some(&hidden));
            assert!(
                p.rows
                    .iter()
                    .any(|(k, v)| k == "support" && v.contains("dhcpsdns_display=0")),
                "the hidden row must be named: {intent:?} {:?}",
                p.rows
            );
        }
        let shown = dns(Some(true));
        assert!(!for_intent(&set, Some(&shown))
            .rows
            .iter()
            .any(|(k, _)| k == "support"));
        let unknown = dns(None);
        assert!(!for_intent(&set, Some(&unknown))
            .rows
            .iter()
            .any(|(k, _)| k == "support"));
        assert!(!for_intent(&set, None)
            .rows
            .iter()
            .any(|(k, _)| k == "support"));
    }

    /// The confirm has to show what is being given up: the address in hand now and
    /// the cell it will come back on, and it has to say the link drops rather than
    /// leave the user to find out.
    #[test]
    fn a_renew_shows_the_address_now_and_warns_about_the_drop() {
        let snap = Snapshot {
            device: crate::model::Device {
                wan_ip: Some("198.51.100.7".into()),
                ..Default::default()
            },
            connection: crate::model::Connection {
                net_type: "LTE".into(),
                endc: true,
                ..Default::default()
            },
            signal: crate::model::Signal {
                band: Some("B1".into()),
                pci: Some(481),
                ..Default::default()
            },
            ..Snapshot::default()
        };
        let p = for_intent(&WriteIntent::RenewIp, Some(&snap));
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "wan ip now" && v == "198.51.100.7"));
        assert!(p
            .rows
            .iter()
            .any(|(k, v)| k == "connection" && v == "LTE · ENDC on · B1 · pci 481"));
        let w = p.warning.unwrap_or_default();
        assert!(w.contains("drops for a few seconds"), "{w}");
        assert!(w.contains("same address"), "{w}");

        // Nothing read yet: the row says so instead of leaving a blank the user
        // would read as "no address".
        let bare = for_intent(&WriteIntent::RenewIp, None);
        assert!(bare
            .rows
            .iter()
            .any(|(k, v)| k == "wan ip now" && v == "not reported"));
        assert!(bare
            .rows
            .iter()
            .any(|(k, v)| k == "connection" && v == "no snapshot read yet"));
    }
}
