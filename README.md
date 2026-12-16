# app-sample-device-identity

A sample app from [cpecontainers](https://github.com/cpecontainers): a USP
Service that works out what each device in the home is and publishes the
answer in the gateway's data model.

Plenty of apps need to know what a device is. Parental controls want the
children's phones, a security app wants the cameras, a support tool
wants to say "the TV" and not a MAC address. Each one working it out for
itself costs memory the gateway does not have, and they disagree. This
app does it once, for all of them.

It reads nothing the gateway does not already keep. Every interval it
asks the gateway's USP Broker for the host table and for the DHCP
options each device sent when it joined, and from the host name, the
vendor class and the MAC address it works out a category, an operating
system and a confidence. Each answer carries the evidence it came from.
It sees no traffic and sends nothing anywhere.

It is built from the
[cpecontainers app template](https://github.com/cpecontainers/app-template),
on the [usp](https://github.com/cpecontainers/usp) library.

## The object

`Device.X_CPECONTAINERS-IO_DeviceIdentity.`

| Parameter | Type | Access | |
|---|---|---|---|
| `Interval` | unsignedInt | read and write | Seconds between readings, 10 to 3600. Default 60 |
| `DeviceNumberOfEntries` | unsignedInt | read | Rows in `Device` |

`Device.X_CPECONTAINERS-IO_DeviceIdentity.Device.{i}.` has one row per
device the gateway knows, keyed by `PhysAddress`. All read only.

| Parameter | Type | |
|---|---|---|
| `PhysAddress` | string | MAC address |
| `IPAddress` | string | From the host table |
| `HostName` | string | As the gateway recorded it |
| `VendorClass` | string | DHCP option 60, if the device sent one |
| `Fingerprint` | string | DHCP option 55, the options the device asked for, as `1,3,6,15` |
| `PrivateAddress` | boolean | The MAC address is locally administered: made up by the device |
| `Active` | boolean | From the host table |
| `Category` | string | Phone, Tablet, Computer, TV, Streaming device, Smart speaker, Games console, Printer, Connected device or Unknown |
| `OperatingSystem` | string | Android 14, iOS, Windows, webOS and so on, or Unknown |
| `Confidence` | string | High, Medium, Low or None |
| `Evidence` | string | What the answer came from, as `host name iPhone, a private MAC address` |

| Event | Arguments | |
|---|---|---|
| `Identified!` | `PhysAddress`, `Category`, `OperatingSystem`, `Confidence` | Sent the first time a device is seen |

A device keeps its instance number while the gateway knows it, and a
number is not used twice, so `Device.3.` stays the same device between
readings.

## How a device is identified

Two signals count as strong: a host name that matches a rule, and a
vendor class that names an operating system (`android-dhcp-14`,
`MSFT 5.0`). Both, agreeing, is High. One is Medium. Only weak
evidence, a vendor class from a generic DHCP client such as
`udhcp 1.35.0` or a private MAC address, is Low. Nothing at all is
None.

The rules are two tables at the top of `src/identify.rs`, read top to
bottom. A rule is one line, and a new one is the most useful
contribution this repository can take.

The fingerprint is published but no rule reads it yet. It is the field
DHCP fingerprint databases key on, and it is there for a Controller or
another app that has one.

## Use it from a Controller

```
Get           Device.X_CPECONTAINERS-IO_DeviceIdentity.Device.*.Category
GetInstances  Device.X_CPECONTAINERS-IO_DeviceIdentity.Device.
Set           Device.X_CPECONTAINERS-IO_DeviceIdentity.Interval = 300
Add           Device.LocalAgent.Subscription.
                NotifType = Event
                ReferenceList = Device.X_CPECONTAINERS-IO_DeviceIdentity.Identified!
                Enable = true
```

Another app on the gateway reads the same paths through the Broker's
agent socket, the way this app reads the host table.

Each newly identified device is also printed to stdout as one line:

```json
{"app":"device-identity","version":"0.1.0","identified":"02:00:00:00:00:10","category":"Phone","os":"Android 14","confidence":"High","evidence":["host name Pixel-8","vendor class android-dhcp-14","a private MAC address"]}
```

## Settings

| Variable | Sets | Default |
|---|---|---|
| `DEVICE_IDENTITY_INTERVAL_SECONDS` | `Interval` at start | 60 |
| `DEVICE_IDENTITY_CLIENT_SOCKET` | The Broker's socket for clients, to read the host table | `/var/run/usp/broker_agent_path`, then `/run/usp/broker_agent_path` |
| `DEVICE_IDENTITY_SERVICE_SOCKET` | The Broker's socket for Services, to publish | `/var/run/usp/broker_controller_path`, then `/run/usp/broker_controller_path` |

`Interval` set over USP is not kept across a restart.

## Install

The app needs the Broker's sockets inside its container and nothing
else: no network. On prplOS:

```
Device.SoftwareModules.InstallDU(
  URL="docker://ghcr.io/cpecontainers/app-sample-device-identity:<version>-amd64",
  UUID="<a version 5 UUID>",
  ExecutionEnvRef="generic",
  HostObject=[{Source="/var/run/usp", Destination="/run/usp", Options="type=mount,bind,create=dir"}])
```

The tag names the gateway's architecture: prplOS 5.2.1 cannot pull a
multi-architecture image.

The client socket matters. On prplOS 5.2.1 it is not authenticated: a
process that can reach it can read and change the whole data model. An
operator who installs this app is trusting it with that, and can check
what it asks for in `src/gateway.rs`: the host table and the DHCP
server's clients, nothing else, and no writes.

### On RDK-B

RDK-B's software module manager fetches a tar of an OCI bundle over
HTTP, and an install passes the app no settings: they are in the bundle.
The release's `device-identity-rdkb-arm64.tar` works as it is. To change
a setting, make a bundle around the released binary with
[`rdkb/bundle.sh`](rdkb/bundle.sh), which needs `jq`:

```bash
rdkb/bundle.sh device-identity-aarch64-unknown-linux-musl arm64 device-identity.tar \
  DEVICE_IDENTITY_INTERVAL_SECONDS=300
```

Serve it from a host whose name has a dot in it, then:

```
Device.SoftwareModules.InstallDU(
  URL="http://<host>/device-identity.tar",
  UUID="<a UUID>",
  ExecutionEnvRef="default")
```

The bundle gives the app a network namespace of its own with nothing in
it, and binds in the Broker's sockets: it reaches the Broker and nothing
else.

## Footprint

| | |
|---|---|
| Binary, armv7 | 421 KB |
| Binary, aarch64 | 411 KB |
| Binary, mips64 | 599 KB |
| Binary, x86_64 and the image | 454 KB |
| Resident memory, running on prplOS 5.2.1 | 424 KB |
| Threads | 2: the reader and the Broker connection |
| Writes to storage | none |

At most 256 devices are kept, and each value read from the gateway is
cut to 64 bytes. CI fails a binary over 1 MB.

## Where it has run

`compatibility.yaml` holds the record: prplOS 5.2.1, emulated in the
[cpe-labs](https://github.com/ispx-limited/cpe-labs) prplOS harness,
with five home devices simulated on its LAN by DHCP clients sending
different host names, vendor classes and MAC addresses. Each was given
the expected category and operating system, a sixth joining later
became a new row, and the gateway's agent served the table to Get and
GetInstances.

## Build

```bash
cargo run -- --once                         # one reading to stdout, no Service
docker build --target binaries -o out .     # static binaries per architecture
```

## Releases

Each release publishes static binaries for armv7, aarch64, x86_64 and mips64
with `SHA256SUMS` and a build provenance attestation each, and an image
for the same architectures at
`ghcr.io/cpecontainers/app-sample-device-identity:<version>`, signed
with cosign's keyless signing. `image.txt` on the release gives the
image by digest.

Each architecture's image is also tagged by itself, `<version>-amd64`,
`<version>-arm64`, `<version>-armv7` and `<version>-mips64`. `images-by-architecture.txt`
on the release lists them by digest, and each is signed.

Each release also carries `device-identity-rdkb-arm64.tar` and
`device-identity-rdkb-armv7.tar`, for RDK-B, which pulls no image: OCI
bundles around the same binaries, in the same `SHA256SUMS` and
attestations.

## Limitations

- The answers are guesses. A device can call itself anything, and many
  send no host name at all; prplOS then records one it made up,
  `PC-ID-` and a UUID, which matches no rule.
- No rule reads the fingerprint, and the harness could not test one:
  every simulated device used the same DHCP client and asked for the
  same options.
- `Identified!` was not observed on a Controller: the run had no MQTT
  broker. The same library delivers the usp-metrics sample's event.
- Not run on OpenWrt: the iopsys stack cpe-labs builds offers a Service
  socket but no client socket, and the app cannot read the host table
  without one. On RDK-B it read the host table and published its object,
  but the harness puts no device on that gateway's LAN, so it identified
  none there. Not run through a reboot.
- The armv7 RDK-B bundle has not been run. The template's has, as a
  32-bit process on the 64-bit reference image.
- Nothing is kept across a restart. Instance numbers start again.
- DHCPv4 only. A device that uses only IPv6 is identified from its host
  table entry alone.
- Paths with search expressions are not supported by the library's
  Service, so a Controller filters rows itself.
- The data model is described in this README only. There is no BBF data
  model document for it.
