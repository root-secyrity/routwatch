//! The endpoint map, and the capability probe that keeps the UI honest.
//!
//! Verified against a Huawei H122-373 (WEBUI 11.0.2.21). A firmware either
//! answers, or answers an error code: 100003 (ERROR_NO_RIGHT, which this firmware
//! also uses for a path it does not serve), 100002 (ERROR_NOT_SUPPORT) or 100005
//! (ERROR_FORMAT_ERROR). The caller reports that code instead of an empty value.

use crate::error::ApiError;
use crate::router::client::HuaweiClient;

pub struct Spec {
    pub group: &'static str,
    pub path: &'static str,
}

/// Endpoints a privacy audit asks for. A firmware either serves them or refuses
/// with a code; the audit prints the code. Only paths confirmed on a device go
/// here: H122-373 (WEBUI 11.0.2.21) answered 100003 for `ntwk/tr069` on
/// 2026-11-17, so the list is empty and `privacy` declares that in its output.
/// The field names and codes measured are in DOCK/PRIVACY-PROBE.md, local by
/// design.
pub const PRIVACY: &[Spec] = &[];

pub const PROBE: &[Spec] = &[
    Spec {
        group: "signal",
        path: "device/signal",
    },
    Spec {
        group: "device",
        path: "device/information",
    },
    Spec {
        group: "device",
        path: "device/basic_information",
    },
    Spec {
        group: "device",
        path: "device/temperature",
    },
    Spec {
        group: "status",
        path: "monitoring/status",
    },
    Spec {
        group: "traffic",
        path: "monitoring/traffic-statistics",
    },
    Spec {
        group: "traffic",
        path: "monitoring/check-notifications",
    },
    Spec {
        group: "network",
        path: "net/current-plmn",
    },
    Spec {
        group: "network",
        path: "net/net-mode",
    },
    Spec {
        group: "network",
        path: "net/net-mode-list",
    },
    Spec {
        group: "network",
        path: "net/cell-info",
    },
    Spec {
        group: "clients",
        path: "wlan/host-list",
    },
    Spec {
        group: "clients",
        path: "lan/HostInfo",
    },
    Spec {
        group: "clients",
        path: "wlan/basic-settings",
    },
    Spec {
        group: "network",
        path: "dhcp/settings",
    },
    Spec {
        group: "network",
        path: "dialup/connection",
    },
    Spec {
        group: "network",
        path: "dialup/mobile-dataswitch",
    },
    Spec {
        group: "sim",
        path: "pin/status",
    },
    Spec {
        group: "sim",
        path: "pin/simlock",
    },
    Spec {
        group: "security",
        path: "security/firewall-switch",
    },
    Spec {
        group: "security",
        path: "security/mac-filter",
    },
    Spec {
        group: "device",
        path: "global/module-switch",
    },
    Spec {
        group: "device",
        path: "online-update/status",
    },
    Spec {
        group: "device",
        path: "language/current-language",
    },
    Spec {
        group: "device",
        path: "vpn/feature-switch",
    },
    Spec {
        group: "sms",
        path: "sms/sms-count",
    },
    Spec {
        group: "sms",
        path: "sms/config",
    },
    // Known-blocked on this firmware - probed so the UI can say why. The sms
    // block is the only one this note covers: the quota reads below answer on
    // the reference device.
    Spec {
        group: "sms",
        path: "sms/sms-list",
    },
    Spec {
        group: "quota",
        path: "monitoring/month_statistics",
    },
    Spec {
        group: "quota",
        path: "monitoring/start_date",
    },
    Spec {
        group: "device",
        path: "device/antenna_status",
    },
    Spec {
        group: "device",
        path: "ota/status",
    },
    Spec {
        group: "device",
        path: "sntp/get-settings",
    },
    Spec {
        group: "clients",
        path: "wlan/status-switch-settings",
    },
    Spec {
        group: "network",
        path: "net/net-feature-switch",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cap {
    Ok,
    Unsupported(u32),
    Denied(u32),
    Failed(String),
}

impl Cap {
    pub fn state(&self) -> &'static str {
        match self {
            Cap::Ok => "ready",
            Cap::Unsupported(_) => "unsupported",
            Cap::Denied(_) => "denied",
            Cap::Failed(_) => "failed",
        }
    }

    pub fn reason(&self) -> String {
        match self {
            Cap::Ok => "answered".into(),
            Cap::Unsupported(c) => format!("firmware_error_{c}"),
            Cap::Denied(c) => format!("firmware_error_{c}"),
            Cap::Failed(_) => "call_failed".into(),
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Cap::Ok => None,
            // The same sentence the UI shows for this error, so the report and the
            // status bar cannot drift apart.
            Cap::Unsupported(code) => Some(ApiError::Unsupported(*code).to_string()),
            Cap::Denied(_) => Some("reachable but refused for this session/user".into()),
            Cap::Failed(e) => Some(e.clone()),
        }
    }

    pub fn from_err(e: &ApiError) -> Cap {
        match e {
            ApiError::Unsupported(c) => Cap::Unsupported(*c),
            ApiError::Denied(c) => Cap::Denied(*c),
            // A path the firmware does not serve is a missing capability, not a
            // broken box: headless::note_unsupported already reads a 404 this way.
            ApiError::Http(404) => Cap::Unsupported(404),
            other => Cap::Failed(other.to_string()),
        }
    }
}

pub struct ProbeResult {
    pub group: &'static str,
    pub path: &'static str,
    pub cap: Cap,
}

pub fn probe_all(c: &mut HuaweiClient) -> Vec<ProbeResult> {
    PROBE
        .iter()
        .map(|spec| {
            let cap = match c.get(spec.path) {
                Ok(_) => Cap::Ok,
                Err(e) => Cap::from_err(&e),
            };
            ProbeResult {
                group: spec.group,
                path: spec.path,
                cap,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_endpoint_is_unsupported_not_failed() {
        assert_eq!(Cap::from_err(&ApiError::Http(404)), Cap::Unsupported(404));
        assert!(matches!(
            Cap::from_err(&ApiError::Http(500)),
            Cap::Failed(_)
        ));
    }

    #[test]
    fn detail_names_the_firmware_code() {
        assert_eq!(
            Cap::Unsupported(100003).detail().unwrap(),
            "the firmware refused this request (100003 ERROR_NO_RIGHT)"
        );
        assert_eq!(
            Cap::Unsupported(100002).detail().unwrap(),
            "the firmware does not serve this request (100002 ERROR_NOT_SUPPORT)"
        );
        assert_eq!(Cap::Unsupported(100003).state(), "unsupported");
        assert_eq!(Cap::Unsupported(100002).reason(), "firmware_error_100002");
    }

    #[test]
    fn the_quota_paths_use_the_firmware_spelling() {
        for spec in PROBE {
            if spec.group == "quota" {
                assert!(
                    spec.path.contains('_'),
                    "{} must use the underscore form Huawei serves",
                    spec.path
                );
                assert!(!spec.path.contains('-'), "{} is hyphenated", spec.path);
            }
        }
    }
}
