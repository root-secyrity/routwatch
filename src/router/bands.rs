//! Band-mask arithmetic. The firmware uses bit (band-1) in a 64-bit mask, and
//! the "all bands" value differs per model - it must be read from the device,
//! never hardcoded (the Electron app hardcodes 0x3FFFFFFF and silently drops
//! bands 38-43).

use crate::xml::Node;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandDef {
    pub band: Option<u8>,
    pub label: String,
    pub value: u64,
}

/// Frequency class, used only to group the grid on the Bands tab. The order of
/// the variants is the order the screen draws: long range first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BandClass {
    Low,
    Mid,
    High,
    Other,
}

impl BandClass {
    pub const ALL: [BandClass; 4] = [
        BandClass::Low,
        BandClass::Mid,
        BandClass::High,
        BandClass::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BandClass::Low => "low",
            BandClass::Mid => "mid",
            BandClass::High => "high",
            BandClass::Other => "other",
        }
    }
}

/// LTE band -> class. Display only: no mask arithmetic happens here, and a band
/// this table has never heard of is `Other`, so the grid can still draw it.
pub fn class_of(band: u8) -> BandClass {
    match band {
        5 | 8 | 12 | 13 | 14 | 17 | 18 | 19 | 20 | 26 | 27 | 28 | 29 | 67 | 71 => BandClass::Low,
        1 | 2 | 3 | 4 | 9 | 10 | 25 | 32 | 34 | 39 | 65 | 66 => BandClass::Mid,
        7 | 38 | 40 | 41 | 42 | 43 | 48 => BandClass::High,
        _ => BandClass::Other,
    }
}

/// The exact XML payload `net/net-mode` expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandPayload {
    pub network_mode: String,
    pub network_band: String,
    pub lte_band: String,
    pub network_option: Option<String>,
}

impl BandPayload {
    pub fn xml(&self) -> String {
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><request><NetworkMode>{}</NetworkMode><NetworkBand>{}</NetworkBand><LTEBand>{}</LTEBand>",
            self.network_mode, self.network_band, self.lte_band
        );
        if let Some(opt) = &self.network_option {
            body.push_str(&format!("<NetworkOption>{opt}</NetworkOption>"));
        }
        body.push_str("</request>");
        body
    }
}

/// Map the friendly CLI/TUI spelling to the firmware's code.
pub fn mode_code(mode: &str) -> Option<&'static str> {
    match mode.to_ascii_lowercase().as_str() {
        "auto" | "00" => Some("00"),
        "4g" | "lte" | "03" => Some("03"),
        "5g" | "nr" | "08" => Some("08"),
        _ => None,
    }
}

pub fn option_code(option: &str) -> Option<&'static str> {
    match option.to_ascii_lowercase().as_str() {
        "nsa" | "0" => Some("0"),
        "sa" | "1" => Some("1"),
        "both" | "sa+nsa" | "2" => Some("2"),
        _ => None,
    }
}

/// A mode code by the name the Bands panel and the review give it; an
/// unknown code is shown as it is.
pub fn mode_name(code: &str) -> &str {
    match code {
        "00" => "Auto",
        "03" => "4G only",
        "08" => "5G NR",
        other => other,
    }
}

/// An NR option code with the word [`option_code`] accepts for it; an
/// unknown code is shown as it is, with no meaning given.
pub fn option_name(code: &str) -> String {
    match code {
        "0" => "0 (nsa)".into(),
        "1" => "1 (sa)".into(),
        "2" => "2 (sa+nsa)".into(),
        other => other.into(),
    }
}

/// "1,3,5" / "b1 b3" -> [1, 3, 5]
pub fn parse_list(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for part in s.split([',', ' ', '+']) {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        let digits = t.trim_start_matches(['B', 'b']);
        let band: u8 = digits.parse().map_err(|_| format!("not a band: {t:?}"))?;
        if !(1..=64).contains(&band) {
            return Err(format!("band out of range 1..64: {band}"));
        }
        if !out.contains(&band) {
            out.push(band);
        }
    }
    if out.is_empty() {
        return Err("no bands given".into());
    }
    Ok(out)
}

/// Build the payload for a mode + selection. For Auto the NetworkBand is the
/// device's own all-bands value, not a hardcoded constant.
pub fn resolve(
    mode_code: &str,
    selected: &[u8],
    lte_all: Option<&str>,
    network_all: Option<&str>,
    option: Option<&str>,
) -> BandPayload {
    let lte = to_hex(mask_from_bands(selected));
    let network_band = if mode_code == "00" {
        network_all.or(lte_all).unwrap_or(&lte).to_string()
    } else {
        lte.clone()
    };
    BandPayload {
        network_mode: mode_code.to_string(),
        network_band,
        lte_band: lte,
        network_option: if mode_code == "08" {
            option.map(str::to_string).or_else(|| Some("0".into()))
        } else {
            None
        },
    }
}

/// Bit = band - 1, so the mask holds bands 1..=64 and nothing else: a value
/// outside that range has no bit and is dropped, never shifted into a panic.
pub fn mask_from_bands(bands: &[u8]) -> u64 {
    bands
        .iter()
        .filter(|b| (1..=64).contains(*b))
        .fold(0u64, |acc, b| acc | (1u64 << (b - 1) as u32))
}

pub fn bands_from_mask(mask: u64) -> Vec<u8> {
    (1..=64u8)
        .filter(|b| mask & (1u64 << (b - 1) as u32) != 0)
        .collect()
}

pub fn to_hex(mask: u64) -> String {
    format!("{mask:X}")
}

pub fn from_hex(s: &str) -> Option<u64> {
    let t = s.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    u64::from_str_radix(t, 16).ok()
}

/// What `net/net-mode-list` reports: the list a user picks from, plus two
/// different "all bands" values. `BandList` carries the 32-bit network mask and
/// `LTEBandList` the 64-bit LTE one; feeding one to the other silently drops
/// bands 38-43 or sends a mask the device did not advertise.
pub struct BandCatalog {
    pub defs: Vec<BandDef>,
    pub lte_all: Option<u64>,
    pub network_all: Option<u64>,
}

/// Read the device's supported-band list and both all-bands masks.
pub fn from_net_mode_list(n: &Node) -> BandCatalog {
    let mut defs = Vec::new();
    let mut lte_all = None;
    let mut network_all = None;

    if let Some(list) = n.find("BandList") {
        for entry in list.children_named("Band") {
            if entry
                .value("Name")
                .map(|v| v.eq_ignore_ascii_case("all bands"))
                == Some(true)
            {
                network_all = entry.value("Value").and_then(from_hex);
            }
        }
    }

    if let Some(list) = n.find("LTEBandList") {
        for entry in list.children_named("LTEBand") {
            let name = entry.value("Name").unwrap_or("").to_string();
            let value = entry.value("Value").and_then(from_hex);
            if name.eq_ignore_ascii_case("all bands") {
                if lte_all.is_none() {
                    lte_all = value;
                }
                continue;
            }
            for band in parse_bc_list(&name) {
                defs.push(BandDef {
                    band: Some(band),
                    label: format!("B{band}"),
                    value: 1u64 << (band - 1) as u32,
                });
            }
        }
    }
    defs.sort_by_key(|d| d.band.unwrap_or(0));
    defs.dedup_by_key(|d| d.band);
    BandCatalog {
        defs,
        lte_all,
        network_all,
    }
}

/// "LTE BC1/LTE BC3/LTE BC20" -> [1, 3, 20]
fn parse_bc_list(name: &str) -> Vec<u8> {
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let is_bc = (bytes[i] == b'B' || bytes[i] == b'b')
            && (bytes[i + 1] == b'C' || bytes[i + 1] == b'c');
        if is_bc {
            i += 2;
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i > start {
                if let Ok(b) = name[start..i].parse::<u8>() {
                    if (1..=64).contains(&b) {
                        out.push(b);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::parse;

    /// Scrubbed capture: identifiers replaced, inline so no private data ships.
    const NETMODE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<response>
<AccessList>
<Access>00</Access>
<Access>08</Access>
<Access>03</Access>
</AccessList>
<BandList>
<Band>
<Name>All bands</Name>
<Value>3fffffff</Value>
</Band>
</BandList>
<LTEBandList>
<LTEBand>
<Name>LTE BC1&#x2F;LTE BC3&#x2F;LTE BC5&#x2F;LTE BC7&#x2F;LTE BC8&#x2F;LTE BC20&#x2F;LTE BC28&#x2F;LTE BC32&#x2F;LTE BC34&#x2F;LTE BC38&#x2F;LTE BC39&#x2F;LTE BC40&#x2F;LTE BC41&#x2F;LTE BC42&#x2F;LTE BC43</Name>
<Value>7e2880800d5</Value>
</LTEBand>
<LTEBand>
<Name>All bands</Name>
<Value>7fffffffffffffff</Value>
</LTEBand>
</LTEBandList>
</response>"#;

    #[test]
    fn parses_the_real_device_list() {
        let doc = parse(NETMODE_XML).unwrap();
        let catalog = from_net_mode_list(&doc);
        assert_eq!(catalog.defs.len(), 15);
        assert!(
            catalog.defs.iter().any(|d| d.band == Some(7)),
            "B7 missing from the app's old constant list"
        );
        assert_eq!(catalog.lte_all, from_hex("7fffffffffffffff"));
        assert_eq!(catalog.network_all, from_hex("3fffffff"));
    }

    #[test]
    fn payload_for_4g_matches_firmware_shape() {
        let p = resolve("03", &[1, 3, 5], Some("7fffffffffffffff"), None, None);
        assert_eq!(p.lte_band, "15");
        assert_eq!(p.network_band, "15");
        assert_eq!(p.network_option, None);
        assert!(p.xml().starts_with("<?xml"));
        assert!(p.xml().contains("<NetworkMode>03</NetworkMode>"));
        assert!(p.xml().contains("<LTEBand>15</LTEBand>"));
        assert!(!p.xml().contains("NetworkOption"));
    }

    #[test]
    fn auto_uses_the_device_all_bands_mask() {
        let p = resolve("00", &[1, 3], Some("7fffffffffffffff"), None, None);
        assert_eq!(p.network_band, "7fffffffffffffff");
        assert_eq!(p.lte_band, "5");
    }

    #[test]
    fn auto_sends_the_network_mask_not_the_lte_one() {
        // The device reports two different all-bands values; NetworkBand must
        // carry the 32-bit one, LTEBand the 64-bit one.
        let p = resolve(
            "00",
            &[1, 3],
            Some("7fffffffffffffff"),
            Some("3FFFFFFF"),
            None,
        );
        assert_eq!(p.network_band, "3FFFFFFF");
        assert_eq!(p.lte_band, "5");
    }

    #[test]
    fn five_g_carries_the_nr_option() {
        let p = resolve("08", &[1], None, None, Some("1"));
        assert_eq!(p.network_option.as_deref(), Some("1"));
        assert!(p.xml().contains("<NetworkOption>1</NetworkOption>"));
        // default when the caller gives nothing
        assert_eq!(
            resolve("08", &[1], None, None, None)
                .network_option
                .as_deref(),
            Some("0")
        );
    }

    #[test]
    fn parses_cli_spellings() {
        assert_eq!(parse_list("1,3,5").unwrap(), vec![1, 3, 5]);
        assert_eq!(parse_list("b1 b3 b3").unwrap(), vec![1, 3]);
        assert!(parse_list("abc").is_err());
        assert!(parse_list("99").is_err());
        assert!(parse_list("").is_err());
        assert_eq!(mode_code("4G"), Some("03"));
        assert_eq!(mode_code("auto"), Some("00"));
        assert_eq!(option_code("sa+nsa"), Some("2"));
    }

    #[test]
    fn current_mask_round_trips() {
        // The live router reports LTEBand 88080095 -> B1,B3,B5,B8,B20,B28,B32
        let mask = from_hex("88080095").unwrap();
        assert_eq!(bands_from_mask(mask), vec![1, 3, 5, 8, 20, 28, 32]);
        assert_eq!(mask_from_bands(&[1, 3, 5, 8, 20, 28, 32]), mask);
    }

    #[test]
    fn sixty_four_bit_all_bands_is_not_truncated() {
        let mask = from_hex("7fffffffffffffff").unwrap();
        let bands = bands_from_mask(mask);
        assert_eq!(bands.len(), 63);
        assert!(bands.contains(&43));
        assert_ne!(mask, 0x3FFF_FFFF);
    }

    #[test]
    fn reads_device_list_and_all_bands() {
        let doc = parse(
            "<response><LTEBandList>\
             <LTEBand><Name>LTE BC1/LTE BC3/LTE BC5/LTE BC7/LTE BC8/LTE BC20/LTE BC28/LTE BC32/LTE BC34/LTE BC38/LTE BC39/LTE BC40/LTE BC41/LTE BC42/LTE BC43</Name><Value>7e2880800d5</Value></LTEBand>\
             <LTEBand><Name>All bands</Name><Value>7fffffffffffffff</Value></LTEBand>\
             </LTEBandList></response>",
        )
        .unwrap();
        let catalog = from_net_mode_list(&doc);
        assert_eq!(catalog.defs.len(), 15);
        assert!(
            catalog.defs.iter().any(|d| d.band == Some(7)),
            "B7 is supported by the router"
        );
        assert_eq!(catalog.lte_all, from_hex("7fffffffffffffff"));
    }

    #[test]
    fn class_of_covers_the_bands_this_firmware_lists() {
        for b in [1u8, 3, 5, 8, 20, 28, 32, 34, 38, 39, 40, 41, 42, 43] {
            assert_ne!(class_of(b), BandClass::Other, "B{b} has no class");
        }
        assert_eq!(class_of(20), BandClass::Low);
        assert_eq!(class_of(8), BandClass::Low);
        assert_eq!(class_of(1), BandClass::Mid);
        assert_eq!(class_of(3), BandClass::Mid);
        assert_eq!(class_of(41), BandClass::High);
        assert_eq!(
            class_of(66),
            BandClass::Mid,
            "a band this firmware never lists still has a class"
        );
        assert_eq!(
            class_of(99),
            BandClass::Other,
            "unknown is a class, not an error"
        );
    }
}
