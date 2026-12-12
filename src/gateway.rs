//! What the gateway knows about each device, read from its data model
//! through the USP Broker: the host table, and the DHCP server's record of
//! the options each device sent. Standard TR-181 paths only.

use crate::identify::Facts;
use std::time::Duration;
use usp::client::{Client, Found};

/// Devices kept from one reading, and characters of any one value. A home
/// has tens of devices; the bounds are for the gateway that reports
/// thousands, or a device that names itself with a kilobyte.
pub const MAX_DEVICES: usize = 256;
const MAX_VALUE: usize = 64;

const HOSTS: &str = "Device.Hosts.Host.";
const CLIENTS: &str = "Device.DHCPv4.Server.Pool.";

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Seen {
    pub facts: Facts,
    pub ip: String,
    pub active: bool,
    /// DHCP option 55, the options the device asked for, in its order:
    /// the field DHCP fingerprint databases key on.
    pub fingerprint: String,
}

fn clip(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_VALUE)
        .collect()
}

fn hex(value: &str) -> Vec<u8> {
    (0..value.len() / 2)
        .filter_map(|i| u8::from_str_radix(value.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

/// A DHCP option's value as text, as option 12 and 60 carry it.
fn text(value: &str) -> String {
    clip(&String::from_utf8_lossy(&hex(value)))
}

/// The row a parameter belongs to, `Device.Hosts.Host.3.`, and its name
/// under the row, `HostName`. `depth` is how many instance numbers the
/// table path has.
fn split(path: &str, table: &str, depth: usize) -> Option<(String, String)> {
    let rest = path.strip_prefix(table)?;
    let mut parts = rest.splitn(2 * depth, '.');
    let mut row = table.to_string();
    for i in 0..(2 * depth - 1) {
        let seg = parts.next()?;
        row.push_str(seg);
        row.push('.');
        if i % 2 == 0 && seg.parse::<u32>().is_err() {
            return None;
        }
    }
    Some((row, parts.next()?.to_string()))
}

fn group(found: &[Found], table: &str, depth: usize) -> Vec<(String, Vec<(String, String)>)> {
    let mut rows: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (path, value) in found.iter().flat_map(|f| &f.params) {
        let Some((row, name)) = split(path, table, depth) else {
            continue;
        };
        if let Some(at) = rows.iter().position(|(r, _)| *r == row) {
            rows[at].1.push((name, value.clone()));
        } else if rows.len() < 4 * MAX_DEVICES {
            rows.push((row, vec![(name, value.clone())]));
        }
    }
    rows
}

/// The devices the gateway knows, from a Get of the host table and of
/// the DHCP server's clients.
pub fn devices(found: &[Found]) -> Vec<Seen> {
    // What each DHCP client sent, by its MAC address: the option rows of a
    // client sit under it, Pool.{i}.Client.{i}.Option.{i}.
    let mut sent: Vec<(String, String, String, String)> = Vec::new();
    for (_, params) in group(found, CLIENTS, 2) {
        let get = |k: &str| {
            params
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        let mac = get("Chaddr").to_ascii_uppercase();
        if mac.is_empty() {
            continue;
        }
        let option = |tag: &str| {
            params.iter().find_map(|(n, v)| {
                let num = n.strip_prefix("Option.")?.strip_suffix(".Tag")?;
                (v == tag).then(|| get(&format!("Option.{num}.Value")).to_string())
            })
        };
        let fingerprint = option("55").map(|v| {
            hex(&v)
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(",")
        });
        sent.push((
            mac,
            option("60").map(|v| text(&v)).unwrap_or_default(),
            option("12").map(|v| text(&v)).unwrap_or_default(),
            fingerprint.unwrap_or_default(),
        ));
    }

    let mut out: Vec<Seen> = Vec::new();
    for (_, params) in group(found, HOSTS, 1) {
        let get = |k: &str| {
            params
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
                .unwrap_or("")
        };
        let mac = clip(get("PhysAddress")).to_ascii_uppercase();
        if mac.is_empty() || out.iter().any(|s| s.facts.mac == mac) || out.len() == MAX_DEVICES {
            continue;
        }
        let dhcp = sent.iter().find(|(m, ..)| *m == mac);
        let host_name = match clip(get("HostName")) {
            name if !name.is_empty() => name,
            _ => dhcp.map(|d| d.2.clone()).unwrap_or_default(),
        };
        out.push(Seen {
            facts: Facts {
                mac,
                host_name,
                vendor_class: dhcp.map(|d| d.1.clone()).unwrap_or_default(),
            },
            ip: clip(get("IPAddress")),
            active: matches!(get("Active"), "true" | "1"),
            fingerprint: dhcp.map(|d| d.3.clone()).unwrap_or_default(),
        });
    }
    out
}

/// Reads the gateway once. The connection is made for the read and
/// dropped after it, so a Broker that restarts costs one reading.
pub fn read(socket: Option<&str>) -> Result<Vec<Seen>, String> {
    let mut client = Client::connect(socket, "os::device-identity-reader", Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    let paths = [
        "Device.Hosts.Host.*.PhysAddress",
        "Device.Hosts.Host.*.HostName",
        "Device.Hosts.Host.*.IPAddress",
        "Device.Hosts.Host.*.Active",
        "Device.DHCPv4.Server.Pool.*.Client.*.Chaddr",
        "Device.DHCPv4.Server.Pool.*.Client.*.Option.*.Tag",
        "Device.DHCPv4.Server.Pool.*.Client.*.Option.*.Value",
    ];
    let found = client.get(&paths).map_err(|e| e.to_string())?;
    // The host table is the one the app cannot do without. DHCP options
    // only sharpen the answer, so a gateway that refuses them still works.
    if let Some((code, message)) = found
        .iter()
        .find(|f| f.requested.starts_with(HOSTS))
        .and_then(|f| f.error.clone())
    {
        return Err(format!("{HOSTS}: USP error {code}: {message}"));
    }
    Ok(devices(&found))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(params: &[(&str, &str)]) -> Found {
        Found {
            requested: "x".into(),
            error: None,
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn joins_the_host_table_with_what_the_dhcp_client_sent() {
        let seen = devices(&[
            found(&[
                ("Device.Hosts.Host.1.PhysAddress", "02:00:00:00:00:10"),
                ("Device.Hosts.Host.1.HostName", ""),
                ("Device.Hosts.Host.1.IPAddress", "192.168.1.2"),
                ("Device.Hosts.Host.1.Active", "true"),
                ("Device.Hosts.Host.2.PhysAddress", "3c:52:82:00:00:01"),
                ("Device.Hosts.Host.2.HostName", "DESKTOP-4F2K9QX"),
                ("Device.Hosts.Host.2.Active", "false"),
            ]),
            found(&[
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Chaddr",
                    "02:00:00:00:00:10",
                ),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.1.Tag", "60"),
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Option.1.Value",
                    "616e64726f69642d646863702d3134",
                ),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.3.Tag", "12"),
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Option.3.Value",
                    "506978656c2d38",
                ),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.7.Tag", "55"),
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Option.7.Value",
                    "0103060c0f1c2a",
                ),
            ]),
        ]);
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0].facts,
            Facts {
                mac: "02:00:00:00:00:10".into(),
                host_name: "Pixel-8".into(),
                vendor_class: "android-dhcp-14".into()
            }
        );
        assert_eq!(
            (
                seen[0].ip.as_str(),
                seen[0].active,
                seen[0].fingerprint.as_str()
            ),
            ("192.168.1.2", true, "1,3,6,12,15,28,42")
        );
        assert_eq!(
            (
                seen[1].facts.mac.as_str(),
                seen[1].facts.host_name.as_str(),
                seen[1].active
            ),
            ("3C:52:82:00:00:01", "DESKTOP-4F2K9QX", false)
        );
        assert_eq!(seen[1].facts.vendor_class, "");
    }

    #[test]
    fn hostile_values_are_clipped_and_cleaned() {
        let long = "41".repeat(500);
        let seen = devices(&[
            found(&[("Device.Hosts.Host.1.PhysAddress", "02:00:00:00:00:10")]),
            found(&[
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Chaddr",
                    "02:00:00:00:00:10",
                ),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.1.Tag", "12"),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.1.Value", &long),
                ("Device.DHCPv4.Server.Pool.1.Client.1.Option.2.Tag", "60"),
                (
                    "Device.DHCPv4.Server.Pool.1.Client.1.Option.2.Value",
                    "610a62",
                ),
            ]),
        ]);
        assert_eq!(seen[0].facts.host_name.len(), MAX_VALUE);
        assert_eq!(seen[0].facts.vendor_class, "ab");
    }
}
