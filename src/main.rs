//! What each device in the home is, worked out from what the gateway
//! already knows, and published in the gateway's data model.
//!
//! Every interval the app reads the host table and the DHCP server's
//! record of each device through the USP Broker, as a client, and works out
//! a category, an operating system and a confidence, with the evidence. It
//! publishes the answer as a USP Service, a row per device under
//! `Device.X_CPECONTAINERS-IO_DeviceIdentity.Device.`, where a Controller
//! and any other app on the gateway can read it. Identification done once,
//! for every app that needs it.

mod gateway;
mod identify;

use gateway::Seen;
use identify::Identity;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use usp::service::{Model, Param, Schema, Table};

const INTERVAL_RANGE: std::ops::RangeInclusive<u64> = 10..=3600;

const fn read_only(name: &'static str, ty: u8) -> Param {
    Param {
        name,
        ty,
        writable: false,
    }
}

static SCHEMA: Schema = Schema {
    endpoint: "os::device-identity",
    root: "Device.X_CPECONTAINERS-IO_DeviceIdentity.",
    data_model_uri: "urn:cpecontainers-io:device-identity-1-0-0",
    params: &[Param {
        name: "Interval",
        ty: usp::UNSIGNED_INT,
        writable: true,
    }],
    events: &[(
        "Identified!",
        &["PhysAddress", "Category", "OperatingSystem", "Confidence"],
    )],
    tables: &[Table {
        name: "Device",
        key: "PhysAddress",
        params: &[
            read_only("PhysAddress", usp::STRING),
            read_only("IPAddress", usp::STRING),
            read_only("HostName", usp::STRING),
            read_only("VendorClass", usp::STRING),
            read_only("Fingerprint", usp::STRING),
            read_only("PrivateAddress", usp::BOOLEAN),
            read_only("Active", usp::BOOLEAN),
            read_only("Category", usp::STRING),
            read_only("OperatingSystem", usp::STRING),
            read_only("Confidence", usp::STRING),
            read_only("Evidence", usp::STRING),
        ],
    }],
};

struct Row {
    seen: Seen,
    identity: Identity,
}

struct State {
    interval: u64,
    /// Rows by instance number, which a device keeps while it is known.
    rows: Vec<(u32, Row)>,
    next: u32,
}

impl State {
    /// Takes a reading. Returns the devices identified for the first time.
    fn update(&mut self, seen: Vec<Seen>) -> Vec<(String, Identity)> {
        let mut new = Vec::new();
        let mut rows = Vec::with_capacity(seen.len());
        for s in seen {
            let identity = identify::identify(&s.facts);
            let number = match self
                .rows
                .iter()
                .position(|(_, r)| r.seen.facts.mac == s.facts.mac)
            {
                Some(at) => self.rows.swap_remove(at).0,
                None => {
                    self.next += 1;
                    new.push((s.facts.mac.clone(), identity.clone()));
                    self.next
                }
            };
            rows.push((number, Row { seen: s, identity }));
        }
        rows.sort_by_key(|(n, _)| *n);
        self.rows = rows;
        new
    }
}

impl Model for State {
    fn values(&self) -> Vec<(&'static str, String)> {
        vec![("Interval", self.interval.to_string())]
    }

    fn set(&mut self, settings: &[(String, String)]) -> Result<(), (String, String)> {
        let mut interval = self.interval;
        for (name, value) in settings {
            match name.as_str() {
                "Interval" => {
                    interval = value
                        .parse()
                        .ok()
                        .filter(|v| INTERVAL_RANGE.contains(v))
                        .ok_or_else(|| {
                            (name.clone(), "Interval is 10 to 3600 seconds".to_string())
                        })?;
                }
                _ => return Err((name.clone(), "parameter is not writable".to_string())),
            }
        }
        self.interval = interval;
        Ok(())
    }

    fn rows(&self, _table: &str) -> Vec<(u32, Vec<(&'static str, String)>)> {
        self.rows
            .iter()
            .map(|(n, r)| {
                let s = &r.seen;
                (
                    *n,
                    vec![
                        ("PhysAddress", s.facts.mac.clone()),
                        ("IPAddress", s.ip.clone()),
                        ("HostName", s.facts.host_name.clone()),
                        ("VendorClass", s.facts.vendor_class.clone()),
                        ("Fingerprint", s.fingerprint.clone()),
                        (
                            "PrivateAddress",
                            identify::private_address(&s.facts.mac).to_string(),
                        ),
                        ("Active", s.active.to_string()),
                        ("Category", r.identity.category.to_string()),
                        ("OperatingSystem", r.identity.os.clone()),
                        ("Confidence", r.identity.confidence.to_string()),
                        ("Evidence", r.identity.evidence.join(", ")),
                    ],
                )
            })
            .collect()
    }
}

fn json_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn line(mac: &str, id: &Identity) -> String {
    format!(
        r#"{{"app":"device-identity","version":"{}","identified":{},"category":{},"os":{},"confidence":"{}","evidence":[{}]}}"#,
        env!("CARGO_PKG_VERSION"),
        json_string(mac),
        json_string(id.category),
        json_string(&id.os),
        id.confidence,
        id.evidence
            .iter()
            .map(|e| json_string(e))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn main() {
    // The app is its container's first process, which gets no stop
    // signal unless it asks: without this a stop waits for the kill.
    usp::stop::exit_on_signal();
    let once = std::env::args().any(|a| a == "--once");
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let interval = match env("DEVICE_IDENTITY_INTERVAL_SECONDS").map(|v| v.parse::<u64>()) {
        None => 60,
        Some(Ok(v)) if INTERVAL_RANGE.contains(&v) => v,
        Some(_) => {
            eprintln!("device-identity: DEVICE_IDENTITY_INTERVAL_SECONDS is 10 to 3600");
            std::process::exit(2);
        }
    };
    let client_socket = env("DEVICE_IDENTITY_CLIENT_SOCKET");
    let state = Arc::new(Mutex::new(State {
        interval,
        rows: Vec::new(),
        next: 0,
    }));
    let service = (!once).then(|| {
        usp::service::start(
            &SCHEMA,
            state.clone(),
            env("DEVICE_IDENTITY_SERVICE_SOCKET"),
        )
    });

    loop {
        let started = Instant::now();
        match gateway::read(client_socket.as_deref()) {
            Ok(seen) => {
                let new = state.lock().unwrap().update(seen);
                for (mac, id) in new {
                    println!("{}", line(&mac, &id));
                    if let Some(service) = &service {
                        service.event(
                            "Identified!",
                            &[
                                ("PhysAddress", mac),
                                ("Category", id.category.to_string()),
                                ("OperatingSystem", id.os.clone()),
                                ("Confidence", id.confidence.to_string()),
                            ],
                        );
                    }
                }
            }
            Err(e) => eprintln!("device-identity: reading the gateway: {e}"),
        }
        if once {
            return;
        }
        // Slept a second at a time, so a Set of Interval takes effect
        // within the second.
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if started.elapsed().as_secs() >= state.lock().unwrap().interval {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use identify::Facts;

    fn seen(mac: &str, name: &str) -> Seen {
        Seen {
            facts: Facts {
                mac: mac.into(),
                host_name: name.into(),
                vendor_class: String::new(),
            },
            active: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_device_keeps_its_instance_number_and_numbers_are_not_reused() {
        let mut s = State {
            interval: 60,
            rows: Vec::new(),
            next: 0,
        };
        let new = s.update(vec![seen("A", "iPhone"), seen("B", "LGwebOSTV")]);
        assert_eq!(new.len(), 2);
        assert!(s.update(vec![seen("B", "LGwebOSTV")]).is_empty());
        let new = s.update(vec![seen("B", "LGwebOSTV"), seen("C", "xbox")]);
        assert_eq!(new.len(), 1);
        let numbers: Vec<(u32, String)> = s
            .rows
            .iter()
            .map(|(n, r)| (*n, r.seen.facts.mac.clone()))
            .collect();
        assert_eq!(numbers, [(2, "B".to_string()), (3, "C".to_string())]);
    }

    #[test]
    fn rows_carry_the_answer_and_its_evidence() {
        let mut s = State {
            interval: 60,
            rows: Vec::new(),
            next: 0,
        };
        s.update(vec![seen("02:00:00:00:00:10", "iPhone")]);
        let rows = s.rows("Device");
        let get = |k: &str| rows[0].1.iter().find(|(n, _)| *n == k).unwrap().1.clone();
        assert_eq!(
            (
                get("Category"),
                get("OperatingSystem"),
                get("PrivateAddress")
            ),
            ("Phone".into(), "iOS".into(), "true".into())
        );
        assert_eq!(get("Evidence"), "host name iPhone, a private MAC address");
    }

    #[test]
    fn the_line_is_json_whatever_the_device_called_itself() {
        let id = identify::identify(&Facts {
            mac: "x".into(),
            host_name: "iphone\"b\\c\n".into(),
            vendor_class: String::new(),
        });
        assert!(line("x", &id).contains(r#""evidence":["host name iphone\"b\\c\u000a"]"#));
    }
}
