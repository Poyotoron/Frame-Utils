#![forbid(unsafe_code)]

//! システム情報、ログ、および利用可能な制御を取得する。

use anyhow::{bail, Result};
use fu_core::traits::{
    CapValue, Capability, CapabilityId, LogSource, SystemBackend, SystemInfo, Telemetry,
};
use quick_xml::{events::Event, Reader};
use serde::Serialize;
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PropertyInfo {
    pub object_path: String,
    pub interface: String,
    pub name: String,
    pub signature: String,
    pub writable: bool,
}

pub fn parse_introspection(xml: &str) -> Result<Vec<PropertyInfo>> {
    parse_introspection_at(xml, "/com/steampowered/SteamOSManager1")
}

pub fn parse_introspection_at(xml: &str, object_path: &str) -> Result<Vec<PropertyInfo>> {
    let mut reader = Reader::from_str(xml);
    let mut interface = String::new();
    let mut properties = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(event) if event.name().as_ref() == b"interface" => {
                interface = event
                    .attributes()
                    .flatten()
                    .find(|a| a.key.as_ref() == b"name")
                    .map(|a| String::from_utf8_lossy(a.value.as_ref()).into_owned())
                    .unwrap_or_default();
            }
            Event::Start(event) | Event::Empty(event) if event.name().as_ref() == b"property" => {
                let mut name = String::new();
                let mut signature = String::new();
                let mut access = String::new();
                for attribute in event.attributes().flatten() {
                    let value = String::from_utf8_lossy(attribute.value.as_ref()).into_owned();
                    match attribute.key.as_ref() {
                        b"name" => name = value,
                        b"type" => signature = value,
                        b"access" => access = value,
                        _ => {}
                    }
                }
                if !name.is_empty() {
                    properties.push(PropertyInfo {
                        object_path: object_path.into(),
                        interface: interface.clone(),
                        name: name.clone(),
                        signature,
                        writable: access == "readwrite"
                            && is_allowlisted_property(&interface, &name),
                    });
                }
            }
            Event::End(event) if event.name().as_ref() == b"interface" => interface.clear(),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(properties)
}

pub mod worker;

pub use fu_core::capability::{read_constraints, CapabilityConstraints};

pub fn is_allowlisted(interface: &str) -> bool {
    fu_core::capability::is_writable_interface(interface)
}

/// 既知のインターフェースでも、明示されたプロパティだけを書き込み対象にする。
pub fn is_allowlisted_property(interface: &str, property: &str) -> bool {
    fu_core::capability::is_writable_property(interface, property)
}

/// sysfs の温度、電力、バッテリー、明るさを閲覧用に読み取る。
pub fn read_sysfs(root: &Path) -> Telemetry {
    let mut values = Vec::new();
    for (class, names) in [
        ("hwmon", &["name", "temp", "fan", "power", "in", "curr"][..]),
        (
            "power_supply",
            &["capacity", "status", "current", "voltage", "temp"][..],
        ),
        ("backlight", &["brightness", "max_brightness"][..]),
        ("leds", &["brightness", "max_brightness"][..]),
    ] {
        if let Ok(devices) = fs::read_dir(root.join("sys/class").join(class)) {
            for device in devices.flatten() {
                if class == "leds" && !device.file_name().to_string_lossy().contains("backlight") {
                    continue;
                }
                if let Ok(files) = fs::read_dir(device.path()) {
                    for file in files.flatten() {
                        let name = file.file_name().to_string_lossy().into_owned();
                        if names.iter().any(|prefix| name.starts_with(prefix)) {
                            if let Ok(value) = fs::read_to_string(file.path()) {
                                values.push((
                                    format!(
                                        "{class}/{}/{}",
                                        device.file_name().to_string_lossy(),
                                        name
                                    ),
                                    value.trim().into(),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    Telemetry { values }
}

pub fn sysfs_counts(root: &Path) -> (usize, usize, usize) {
    let count = |name: &str| {
        fs::read_dir(root.join("sys/class").join(name))
            .map(|entries| entries.flatten().count())
            .unwrap_or(0)
    };
    (count("hwmon"), count("power_supply"), count("backlight"))
}

/// バックライト用 LED の件数を返す。
pub fn led_backlight_count(root: &Path) -> usize {
    fs::read_dir(root.join("sys/class/leds"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains("backlight"))
                .count()
        })
        .unwrap_or(0)
}

/// 端末のバージョン情報と閲覧用スクリプトを読み取る。
pub fn deckard_info(directory: &Path) -> (Option<String>, Option<String>) {
    (
        fs::read_to_string(directory.join("version")).ok().map(|v| {
            v.lines()
                .filter(|line| line.split_once('=').is_some_and(|(key, _)| !key.is_empty()))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        fs::read_to_string(directory.join("mesavars.sh")).ok(),
    )
}

pub fn log_sources(directory: &Path) -> Vec<LogSource> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            path.is_file().then(|| LogSource {
                name: entry.file_name().to_string_lossy().into_owned(),
                path,
            })
        })
        .collect()
}

pub fn tail_log(path: &Path, query: Option<&str>) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(256 * 1024)))?;
    let mut buffer = Vec::new();
    file.read_to_end(&mut buffer)?;
    let text = String::from_utf8_lossy(&buffer);
    Ok(match query {
        Some(query) if !query.is_empty() => text
            .lines()
            .filter(|line| line.to_lowercase().contains(&query.to_lowercase()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => text.into_owned(),
    })
}

fn redacted(text: &str, home: &Path, username: &str) -> String {
    fn replace_boundaries(text: &str, needle: &str, replacement: &str) -> String {
        if needle.is_empty() {
            return text.to_owned();
        }
        let mut output = String::new();
        let mut remainder = text;
        while let Some(index) = remainder.find(needle) {
            let before = &remainder[..index];
            let after = &remainder[index + needle.len()..];
            let left = before
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
            let right = after
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
            output.push_str(before);
            if left && right {
                output.push_str(replacement);
            } else {
                output.push_str(needle);
            }
            remainder = after;
        }
        output.push_str(remainder);
        output
    }
    let home = home.to_string_lossy();
    let output = replace_boundaries(text, &home, "<HOME>");
    replace_boundaries(&output, username, "<USER>")
}

#[derive(Serialize)]
struct ExportInfo {
    system: Vec<(String, String)>,
}
/// ログとシステム情報を圧縮して書き出し、指定時には識別情報を隠す。
pub fn export_logs(
    destination: &Path,
    sources: &[LogSource],
    info: &SystemInfo,
    mask: bool,
    home: &Path,
    username: &str,
) -> Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::File::create(destination)?;
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let system = info
        .values
        .iter()
        .map(|(key, value)| {
            let value = if mask && key == "deckard version" {
                value
                    .lines()
                    .map(|line| {
                        if line.starts_with("USER=") {
                            "USER=<REDACTED>".to_owned()
                        } else if line.starts_with("MACHINE=") {
                            "MACHINE=<REDACTED>".to_owned()
                        } else {
                            line.to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect();
    let mut json = serde_json::to_string_pretty(&ExportInfo { system })?;
    if mask {
        json = redacted(&json, home, username);
    }
    add_bytes(&mut tar, "system-info.json", json.as_bytes())?;
    for source in sources {
        let mut text = match tail_log(&source.path, None) {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(path=%source.path.display(), %error, "ログを読み込めません");
                continue;
            }
        };
        if mask {
            text = redacted(&text, home, username);
        }
        let name = format!("logs/{}", source.name.replace(['/', '\\'], "_"));
        add_bytes(&mut tar, &name, text.as_bytes())?;
    }
    tar.finish()?;
    tar.into_inner()?.finish()?.flush()?;
    Ok(())
}
fn add_bytes<W: Write>(tar: &mut tar::Builder<W>, name: &str, bytes: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, name, bytes)?;
    Ok(())
}

#[derive(Default)]
pub struct System {
    pub root: PathBuf,
    pub deckard_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub bus: Option<String>,
    pub properties: Vec<PropertyInfo>,
    #[cfg(target_os = "linux")]
    connection: Option<zbus::blocking::Connection>,
}
impl System {
    pub fn new(deckard_dir: PathBuf, logs_dir: PathBuf) -> Self {
        Self {
            root: PathBuf::from("/"),
            deckard_dir,
            logs_dir,
            ..Self::default()
        }
    }
    /// セッションバス上の利用可能な端末機能を調べる。
    #[cfg(target_os = "linux")]
    pub fn probe_manager(&mut self) {
        self.bus = None;
        self.properties.clear();
        self.connection = None;
        for bus in ["session"] {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(introspect_bus(bus));
            });
            let result = rx.recv_timeout(std::time::Duration::from_secs(2)).ok();
            if let Some(Ok((properties, connection))) = result {
                self.bus = Some(bus.into());
                self.properties = properties;
                self.connection = Some(connection);
                break;
            }
        }
    }
    /// Linux 以外では端末機能の検出を行わない。
    #[cfg(not(target_os = "linux"))]
    pub fn probe_manager(&mut self) {}
}

#[cfg(target_os = "linux")]
fn introspect_bus(bus: &str) -> Result<(Vec<PropertyInfo>, zbus::blocking::Connection)> {
    if bus != "session" {
        bail!("session bus required");
    }
    let connection = zbus::blocking::connection::Builder::session()?
        .method_timeout(std::time::Duration::from_secs(2))
        .build()?;
    let mut paths = vec!["/com/steampowered/SteamOSManager1".to_owned()];
    let mut properties = Vec::new();
    let mut index = 0;
    while index < paths.len() && index < 32 {
        let path = paths[index].clone();
        index += 1;
        let proxy = zbus::blocking::Proxy::new(
            &connection,
            "com.steampowered.SteamOSManager1",
            path.as_str(),
            "org.freedesktop.DBus.Introspectable",
        )?;
        let xml: String = proxy.call("Introspect", &())?;
        properties.extend(parse_introspection_at(&xml, &path)?);
        for child in child_nodes(&xml)? {
            if !child.contains('/') {
                paths.push(format!("{path}/{child}"));
            }
        }
    }
    Ok((properties, connection))
}

#[cfg(target_os = "linux")]
fn child_nodes(xml: &str) -> Result<Vec<String>> {
    let mut reader = Reader::from_str(xml);
    let mut children = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(event) | Event::Empty(event) if event.name().as_ref() == b"node" => {
                if let Some(name) = event
                    .attributes()
                    .flatten()
                    .find(|attribute| attribute.key.as_ref() == b"name")
                {
                    children.push(String::from_utf8_lossy(name.value.as_ref()).into_owned());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(children)
}

impl SystemBackend for System {
    fn probe(&mut self) {
        self.probe_manager();
    }
    fn capabilities(&self) -> Vec<Capability> {
        self.properties
            .iter()
            .map(|p| Capability {
                id: CapabilityId(format!("{}.{}", p.interface, p.name)),
                writable: p.writable,
                signature: p.signature.clone(),
            })
            .collect()
    }
    fn read(&self, id: &CapabilityId) -> Result<CapValue> {
        #[cfg(target_os = "linux")]
        {
            let property = self
                .properties
                .iter()
                .find(|p| id.0 == format!("{}.{}", p.interface, p.name))
                .ok_or_else(|| anyhow::anyhow!("unknown capability"))?;
            let bus = self
                .bus
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("Unsupported"))?;
            if bus != "session" {
                bail!("session bus required");
            }
            let connection = self
                .connection
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("session bus unavailable"))?;
            let proxy = zbus::blocking::Proxy::new(
                connection,
                "com.steampowered.SteamOSManager1",
                property.object_path.as_str(),
                property.interface.as_str(),
            )?;
            let value: zbus::zvariant::OwnedValue = proxy.get_property(&property.name)?;
            match property.signature.as_str() {
                "b" => Ok(CapValue::Bool(bool::try_from(value)?)),
                "u" => Ok(CapValue::Integer(u32::try_from(value)? as i64)),
                "i" => Ok(CapValue::Integer(i32::try_from(value)? as i64)),
                "s" => Ok(CapValue::Text(String::try_from(value)?)),
                "as" => Ok(CapValue::Text(Vec::<String>::try_from(value)?.join("\n"))),
                "au" => Ok(CapValue::Text(
                    Vec::<u32>::try_from(value)?
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join("\n"),
                )),
                "(ss)" => Ok(CapValue::Text(format_string_pair(value)?)),
                _ => Ok(CapValue::Text(format!("{value:?}"))),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = id;
            bail!("Unsupported")
        }
    }
    fn write(&mut self, id: &CapabilityId, value: &CapValue) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            let property = self
                .properties
                .iter()
                .find(|p| id.0 == format!("{}.{}", p.interface, p.name) && p.writable)
                .ok_or_else(|| anyhow::anyhow!("capability is read-only"))?;
            let bus = self
                .bus
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("Unsupported"))?;
            if bus != "session" {
                bail!("session bus required");
            }
            let connection = self
                .connection
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("session bus unavailable"))?;
            let proxy = zbus::blocking::Proxy::new(
                connection,
                "com.steampowered.SteamOSManager1",
                property.object_path.as_str(),
                property.interface.as_str(),
            )?;
            match (property.signature.as_str(), value) {
                ("b", CapValue::Bool(v)) => proxy.set_property(&property.name, v)?,
                ("u", CapValue::Integer(v)) => {
                    proxy.set_property(&property.name, u32::try_from(*v)?)?
                }
                ("i", CapValue::Integer(v)) => {
                    proxy.set_property(&property.name, i32::try_from(*v)?)?
                }
                ("s", CapValue::Text(v)) => proxy.set_property(&property.name, v)?,
                _ => bail!("capability type mismatch"),
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (id, value);
            bail!("Unsupported")
        }
    }
    fn telemetry(&self) -> Telemetry {
        read_sysfs(&self.root)
    }
    fn system_info(&self) -> SystemInfo {
        let (version, mesavars) = deckard_info(&self.deckard_dir);
        let mut values = Vec::new();
        if let Some(version) = version {
            values.push(("deckard version".into(), version));
        }
        if let Some(mesavars) = mesavars {
            values.push(("mesavars.sh".into(), mesavars));
        }
        if let Ok(CapValue::Text(model)) = self.read(&CapabilityId(
            "com.steampowered.SteamOSManager1.Manager2.DeviceModel".into(),
        )) {
            values.push(("DeviceModel".into(), model));
        }
        if let Ok(os) = fs::read_to_string(self.root.join("etc/os-release")) {
            values.push(("os-release".into(), os));
        }
        if let Ok(kernel) = fs::read_to_string(self.root.join("proc/sys/kernel/osrelease")) {
            values.push(("kernel".into(), kernel.trim().into()));
        }
        SystemInfo { values }
    }
    fn log_sources(&self) -> Vec<LogSource> {
        log_sources(&self.logs_dir)
    }
}

/// D-Bus の `(ss)` 構造体を `"1つ目 / 2つ目"` の形の文字列にする。
#[cfg(target_os = "linux")]
fn format_string_pair(value: zbus::zvariant::OwnedValue) -> Result<String> {
    let (first, second) = <(String, String)>::try_from(value)?;
    Ok(format!("{first} / {second}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn manager_rejects_non_session_bus_before_connecting() {
        assert!(introspect_bus("system").is_err());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn string_pair_is_joined_with_slash() {
        use zbus::zvariant::{OwnedValue, Value};
        let value = OwnedValue::try_from(Value::from(("Vendor", "Model"))).unwrap();
        assert_eq!(format_string_pair(value).unwrap(), "Vendor / Model");
        let not_pair = OwnedValue::from(1_u32);
        assert!(format_string_pair(not_pair).is_err());
    }
    #[test]
    fn unknown_property_is_read_only() {
        let xml = r#"<node><interface name="com.steampowered.SteamOSManager1.TdpLimit1"><property name="TdpLimit" type="u" access="readwrite"/></interface><interface name="other.Unknown1"><property name="Value" type="s" access="readwrite"/></interface></node>"#;
        let properties = parse_introspection(xml).unwrap();
        assert!(properties[0].writable);
        assert!(!properties[1].writable);
    }
    #[test]
    fn fixture_allowlist_covers_new_property_names() {
        let xml = include_str!("../../../fixtures/manager.xml");
        let properties = parse_introspection(xml).unwrap();
        assert_eq!(properties.len(), 23);
        let writable: Vec<_> = properties
            .iter()
            .filter(|property| property.writable)
            .map(|property| property.name.as_str())
            .collect();
        for name in ["TdpLimit", "FanControlState", "MaxChargeLevel"] {
            assert!(writable.contains(&name), "{name}");
        }
        assert_eq!(
            writable.len(),
            fu_core::capability::WRITABLE_PROPERTIES.len()
        );
    }
    #[test]
    fn fixture_methods_and_unknown_properties_are_not_writable() {
        let xml = include_str!("../../../fixtures/manager.xml");
        let properties = parse_introspection(xml).unwrap();
        assert!(properties
            .iter()
            .all(|property| property.name != "FactoryReset"));
        assert!(
            properties
                .iter()
                .find(|property| property.name == "ManualGpuClock")
                .unwrap()
                .writable
        );
        for name in [
            "WifiPowerManagementState",
            "Backend",
            "DeviceModel",
            "Value",
            "ManualGpuClockMin",
            "AvailableGpuPerformanceLevels",
        ] {
            assert!(
                !properties
                    .iter()
                    .find(|property| property.name == name)
                    .unwrap()
                    .writable
            );
        }
    }
    #[test]
    fn reads_fixture_tree() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sys/class/power_supply/BAT0");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("capacity"), "42\n").unwrap();
        assert_eq!(read_sysfs(temp.path()).values[0].1, "42");
        assert_eq!(sysfs_counts(temp.path()), (0, 1, 0));
    }
    #[test]
    fn log_tail_search_and_redaction() {
        let temp = tempfile::tempdir().unwrap();
        let log = temp.path().join("sample.log");
        fs::write(&log, "first\n/home/testuser/private\nlast\n").unwrap();
        assert_eq!(
            tail_log(&log, Some("PRIVATE")).unwrap(),
            "/home/testuser/private"
        );
        let destination = temp.path().join("export.tar.gz");
        let info = SystemInfo {
            values: vec![("home".into(), "/home/testuser".into())],
        };
        export_logs(
            &destination,
            &[LogSource {
                name: "sample.log".into(),
                path: log,
            }],
            &info,
            true,
            Path::new("/home/testuser"),
            "testuser",
        )
        .unwrap();
        let reader = flate2::read::GzDecoder::new(fs::File::open(destination).unwrap());
        let mut archive = tar::Archive::new(reader);
        let mut contents = Vec::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            contents.push(text);
        }
        assert_eq!(contents.len(), 2);
        assert!(contents.iter().all(|text| !text.contains("testuser")));
        assert_eq!(
            redacted("deckard deck", Path::new("/home/deck"), "deck"),
            "deckard <USER>"
        );
    }
    #[test]
    fn export_redacts_device_version_identity_fields() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("export.tar.gz");
        let info = SystemInfo {
            values: vec![(
                "deckard version".into(),
                "VERSION=1\nUSER=private-user\nMACHINE=private-host".into(),
            )],
        };
        export_logs(&destination, &[], &info, true, Path::new("/home/a"), "a").unwrap();
        let reader = flate2::read::GzDecoder::new(fs::File::open(destination).unwrap());
        let mut archive = tar::Archive::new(reader);
        let mut entry = archive.entries().unwrap().next().unwrap().unwrap();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        assert!(text.contains("VERSION=1"));
        assert!(text.contains("USER=<REDACTED>"));
        assert!(text.contains("MACHINE=<REDACTED>"));
        assert!(!text.contains("private-user"));
        assert!(!text.contains("private-host"));
    }
}
