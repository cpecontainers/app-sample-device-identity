//! What a device is, from what the gateway learnt when it joined: the host
//! name it gave, the vendor class it sent, and whether its MAC address is
//! one it made up.
//!
//! The rules are a table, read top to bottom, and every answer carries the
//! evidence it came from. They are heuristics: a device can name itself
//! anything, and a guess with its evidence is more use than a confident
//! label without.

/// A device as the gateway saw it.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Facts {
    pub mac: String,
    pub host_name: String,
    /// DHCP option 60.
    pub vendor_class: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    pub category: &'static str,
    pub os: String,
    /// High, Medium, Low or None.
    pub confidence: &'static str,
    pub evidence: Vec<String>,
}

/// Whether a MAC address is locally administered: made up by the device,
/// as phones, tablets and laptops do for privacy on each network.
pub fn private_address(mac: &str) -> bool {
    u8::from_str_radix(mac.get(0..2).unwrap_or(""), 16).is_ok_and(|b| b & 0x02 != 0)
}

enum Match {
    Prefix(&'static str),
    Contains(&'static str),
    Exact(&'static str),
}

impl Match {
    fn test(&self, value: &str) -> bool {
        let v = value.to_ascii_lowercase();
        match self {
            Match::Prefix(p) => v.starts_with(p),
            Match::Contains(p) => v.contains(p),
            Match::Exact(p) => v == *p,
        }
    }
}

/// (what the vendor class matches, operating system, category if it says).
/// An empty operating system means the class names none.
const VENDOR_CLASSES: &[(Match, &str, &str)] = &[
    (Match::Prefix("android-dhcp-"), "Android", "Phone"),
    (Match::Exact("msft 5.0"), "Windows", "Computer"),
    (Match::Prefix("msft"), "Windows", "Computer"),
    (Match::Prefix("dhcpcd-"), "Linux", ""),
    (Match::Prefix("udhcp"), "Embedded Linux", "Connected device"),
];

/// (what the host name matches, category, operating system).
const HOST_NAMES: &[(Match, &str, &str)] = &[
    (Match::Contains("iphone"), "Phone", "iOS"),
    (Match::Contains("ipad"), "Tablet", "iPadOS"),
    (Match::Contains("macbook"), "Computer", "macOS"),
    (Match::Contains("imac"), "Computer", "macOS"),
    (Match::Contains("appletv"), "Streaming device", "tvOS"),
    (Match::Contains("apple-tv"), "Streaming device", "tvOS"),
    (Match::Contains("galaxy-tab"), "Tablet", "Android"),
    (Match::Contains("galaxy"), "Phone", "Android"),
    (Match::Contains("pixel"), "Phone", "Android"),
    (Match::Prefix("android-"), "Phone", "Android"),
    (Match::Prefix("desktop-"), "Computer", "Windows"),
    (Match::Prefix("laptop-"), "Computer", "Windows"),
    (Match::Contains("lgwebostv"), "TV", "webOS"),
    (Match::Contains("bravia"), "TV", ""),
    (Match::Contains("chromecast"), "Streaming device", ""),
    (Match::Contains("roku"), "Streaming device", ""),
    (Match::Contains("firetv"), "Streaming device", "Fire OS"),
    (Match::Contains("fire-tv"), "Streaming device", "Fire OS"),
    (Match::Contains("echo"), "Smart speaker", ""),
    (Match::Contains("sonos"), "Smart speaker", ""),
    (Match::Contains("google-home"), "Smart speaker", ""),
    (Match::Contains("playstation"), "Games console", ""),
    (Match::Prefix("ps4"), "Games console", ""),
    (Match::Prefix("ps5"), "Games console", ""),
    (Match::Contains("xbox"), "Games console", ""),
    (Match::Contains("nintendo"), "Games console", ""),
    (Match::Prefix("npi"), "Printer", ""),
    (Match::Prefix("brn"), "Printer", ""),
    (Match::Contains("epson"), "Printer", ""),
    (Match::Prefix("esp_"), "Connected device", ""),
    (Match::Prefix("esp-"), "Connected device", ""),
    (Match::Contains("shelly"), "Connected device", ""),
    (Match::Contains("tasmota"), "Connected device", ""),
    (Match::Contains("raspberrypi"), "Computer", "Linux"),
];

/// The operating system's version where the vendor class carries one:
/// android-dhcp-14 is Android 14.
fn version(vendor_class: &str) -> Option<&str> {
    let v = vendor_class.strip_prefix("android-dhcp-")?;
    v.bytes()
        .all(|b| b.is_ascii_digit() || b == b'.')
        .then_some(v)
}

pub fn identify(f: &Facts) -> Identity {
    let mut evidence = Vec::new();
    let mut category = "";
    let mut os = String::new();
    let mut strong = 0;
    let mut agree = false;

    let by_name = HOST_NAMES
        .iter()
        .find(|(m, _, _)| !f.host_name.is_empty() && m.test(&f.host_name));
    if let Some((_, c, o)) = by_name {
        category = c;
        os = o.to_string();
        strong += 1;
        evidence.push(format!("host name {}", f.host_name));
    }

    let by_class = VENDOR_CLASSES
        .iter()
        .find(|(m, _, _)| !f.vendor_class.is_empty() && m.test(&f.vendor_class));
    if let Some((_, o, c)) = by_class {
        evidence.push(format!("vendor class {}", f.vendor_class));
        let named = match version(&f.vendor_class) {
            Some(v) => format!("{o} {v}"),
            None => o.to_string(),
        };
        if os.is_empty() || named.starts_with(os.as_str()) {
            agree = !os.is_empty();
            os = named;
        }
        if category.is_empty() {
            category = c;
        }
        // A DHCP client library says little about the device.
        if !o.ends_with("Linux") {
            strong += 1;
        }
    }

    let private = private_address(&f.mac);
    if private {
        evidence.push("a private MAC address".to_string());
    }

    let confidence = match (strong, agree) {
        (2.., true) => "High",
        (1.., _) => "Medium",
        _ if !evidence.is_empty() => "Low",
        _ => "None",
    };
    Identity {
        category: if category.is_empty() {
            "Unknown"
        } else {
            category
        },
        os: if os.is_empty() {
            "Unknown".to_string()
        } else {
            os
        },
        confidence,
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(mac: &str, host_name: &str, vendor_class: &str) -> Facts {
        Facts {
            mac: mac.into(),
            host_name: host_name.into(),
            vendor_class: vendor_class.into(),
        }
    }

    #[test]
    fn an_android_phone_that_names_itself_is_known_well() {
        let i = identify(&facts("02:00:00:00:00:10", "Pixel-8", "android-dhcp-14"));
        assert_eq!(
            (i.category, i.os.as_str(), i.confidence),
            ("Phone", "Android 14", "High")
        );
        assert_eq!(
            i.evidence,
            [
                "host name Pixel-8",
                "vendor class android-dhcp-14",
                "a private MAC address"
            ]
        );
    }

    #[test]
    fn a_windows_pc_by_its_default_name_and_class() {
        let i = identify(&facts("3C:52:82:00:00:01", "DESKTOP-4F2K9QX", "MSFT 5.0"));
        assert_eq!(
            (i.category, i.os.as_str(), i.confidence),
            ("Computer", "Windows", "High")
        );
    }

    #[test]
    fn an_iphone_sends_no_vendor_class() {
        let i = identify(&facts("62:00:00:00:00:01", "iPhone", ""));
        assert_eq!(
            (i.category, i.os.as_str(), i.confidence),
            ("Phone", "iOS", "Medium")
        );
    }

    #[test]
    fn a_tv_by_name_alone() {
        let i = identify(&facts("A8:23:FE:00:00:01", "LGwebOSTV", ""));
        assert_eq!((i.category, i.os.as_str()), ("TV", "webOS"));
    }

    #[test]
    fn a_dhcp_library_alone_is_weak() {
        let i = identify(&facts("A8:23:FE:00:00:01", "", "udhcp 1.36.1"));
        assert_eq!(
            (i.category, i.os.as_str(), i.confidence),
            ("Connected device", "Embedded Linux", "Low")
        );
    }

    #[test]
    fn nothing_known_says_so() {
        let i = identify(&facts("A8:23:FE:00:00:01", "", ""));
        assert_eq!(
            (i.category, i.os.as_str(), i.confidence),
            ("Unknown", "Unknown", "None")
        );
        assert!(i.evidence.is_empty());
        assert_eq!(
            identify(&facts("06:00:00:00:00:01", "", "")).confidence,
            "Low"
        );
    }

    #[test]
    fn private_addresses_are_the_locally_administered_ones() {
        assert!(private_address("02:00:00:00:00:10") && private_address("DA:A1:19:00:00:00"));
        assert!(!private_address("3C:52:82:00:00:01") && !private_address(""));
    }
}
