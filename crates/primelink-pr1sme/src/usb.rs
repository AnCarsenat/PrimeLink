//! Listing USB devices without opening them: from Linux sysfs, or from `lsusb` output. Only
//! descriptors are read; nothing is sent to any device.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbDevice {
    pub vid: u16,
    pub pid: u16,
    pub bus: u16,
    pub dev: u16,
    /// Product string, when the descriptor has one ("SE Blank 6ULL").
    pub product: Option<String>,
    /// sysfs name ("1-2"), when listed from sysfs.
    pub sysname: Option<String>,
}

impl UsbDevice {
    pub fn id(&self) -> (u16, u16) {
        (self.vid, self.pid)
    }

    /// `/dev/bus/usb/BBB/DDD`, the node libusb (and uuu) opens.
    pub fn node(&self) -> PathBuf {
        PathBuf::from(format!("/dev/bus/usb/{:03}/{:03}", self.bus, self.dev))
    }

    pub fn describe(&self) -> String {
        let name = self.product.as_deref().unwrap_or("unnamed device");
        format!(
            "{:04x}:{:04x} {name} (bus {:03} device {:03})",
            self.vid, self.pid, self.bus, self.dev
        )
    }
}

/// Every device under a sysfs `devices` folder (normally `/sys/bus/usb/devices`). Interfaces
/// (`1-2:1.0`) and folders without `idVendor` are skipped.
pub fn scan_sysfs(root: &Path) -> Vec<UsbDevice> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<UsbDevice> = entries
        .flatten()
        .filter_map(|e| read_sysfs_device(&e.path()))
        .collect();
    out.sort_by_key(|d| (d.bus, d.dev));
    out
}

fn read_sysfs_device(dir: &Path) -> Option<UsbDevice> {
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .ok()
            .map(|s| s.trim().to_string())
    };
    let vid = u16::from_str_radix(&read("idVendor")?, 16).ok()?;
    let pid = u16::from_str_radix(&read("idProduct")?, 16).ok()?;
    Some(UsbDevice {
        vid,
        pid,
        bus: read("busnum").and_then(|s| s.parse().ok()).unwrap_or(0),
        dev: read("devnum").and_then(|s| s.parse().ok()).unwrap_or(0),
        product: read("product").filter(|s| !s.is_empty()),
        sysname: dir.file_name().map(|n| n.to_string_lossy().into_owned()),
    })
}

/// Parses `lsusb` lines: `Bus 001 Device 007: ID 15a2:0080 Freescale Semiconductor, Inc. SE Blank 6ULL`.
/// Lines that don't match are ignored.
pub fn parse_lsusb(text: &str) -> Vec<UsbDevice> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("Bus ")?;
            let (bus, rest) = rest.split_once(" Device ")?;
            let (dev, rest) = rest.split_once(": ID ")?;
            let (id, name) = rest.split_once(' ').unwrap_or((rest, ""));
            let (vid, pid) = id.split_once(':')?;
            Some(UsbDevice {
                vid: u16::from_str_radix(vid, 16).ok()?,
                pid: u16::from_str_radix(pid, 16).ok()?,
                bus: bus.trim().parse().ok()?,
                dev: dev.trim().parse().ok()?,
                product: Some(name.trim().to_string()).filter(|s| !s.is_empty()),
                sysname: None,
            })
        })
        .collect()
}

/// What a USB listing means for the wizard's "wait for the calculator" step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SdpScan {
    /// Exactly one i.MX ROM in Serial Download mode: go on.
    One(UsbDevice),
    /// More than one: refuse (connect only the calculator).
    Several(usize),
    /// None, but a G2 running HP OS is connected: the short/RESET did not take.
    HpOsOnly,
    /// None.
    Nothing,
}

pub fn classify(devices: &[UsbDevice]) -> SdpScan {
    let sdp: Vec<_> = devices.iter().filter(|d| d.id() == crate::SDP_ID).collect();
    match sdp.len() {
        1 => SdpScan::One(sdp[0].clone()),
        0 if devices.iter().any(|d| d.id() == crate::HP_G2_ID) => SdpScan::HpOsOnly,
        0 => SdpScan::Nothing,
        n => SdpScan::Several(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;

    const LSUSB: &str = "\
Bus 001 Device 001: ID 1d6b:0002 Linux Foundation 2.0 root hub
Bus 001 Device 007: ID 15a2:0080 Freescale Semiconductor, Inc. SE Blank 6ULL
Bus 002 Device 003: ID 03f0:2441 HP, Inc HP Prime G2 Calculator
garbage line
Bus 003 Device 004: ID 0525:a4a7 Netchip Technology, Inc. Linux-USB Serial Gadget (CDC ACM mode)
";

    #[test]
    fn lsusb_lines() {
        let d = parse_lsusb(LSUSB);
        assert_eq!(d.len(), 4);
        assert_eq!(d[1].id(), crate::SDP_ID);
        assert_eq!(d[1].bus, 1);
        assert_eq!(d[1].dev, 7);
        assert_eq!(
            d[1].product.as_deref(),
            Some("Freescale Semiconductor, Inc. SE Blank 6ULL")
        );
        assert_eq!(d[1].node(), PathBuf::from("/dev/bus/usb/001/007"));
        assert_eq!(d[3].id(), crate::CONSOLE_ID);
    }

    fn fake_dev(
        root: &Path,
        name: &str,
        vid: &str,
        pid: &str,
        bus: u16,
        dev: u16,
        product: Option<&str>,
    ) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("idVendor"), format!("{vid}\n")).unwrap();
        std::fs::write(d.join("idProduct"), format!("{pid}\n")).unwrap();
        std::fs::write(d.join("busnum"), format!("{bus}\n")).unwrap();
        std::fs::write(d.join("devnum"), format!("{dev}\n")).unwrap();
        if let Some(p) = product {
            std::fs::write(d.join("product"), format!("{p}\n")).unwrap();
        }
    }

    #[test]
    fn sysfs_tree() {
        let root = test_dir("sysfs");
        fake_dev(
            &root,
            "usb1",
            "1d6b",
            "0002",
            1,
            1,
            Some("xHCI Host Controller"),
        );
        fake_dev(&root, "1-2", "15a2", "0080", 1, 9, Some("SE Blank 6ULL"));
        fake_dev(&root, "2-1", "03f0", "2441", 2, 3, None);
        // An interface folder: no idVendor (Windows can't name a folder with ':').
        let iface = if cfg!(windows) { "1-2.1.0" } else { "1-2:1.0" };
        std::fs::create_dir_all(root.join(iface)).unwrap();
        let d = scan_sysfs(&root);
        assert_eq!(d.len(), 3);
        let sdp = d.iter().find(|d| d.id() == crate::SDP_ID).unwrap();
        assert_eq!(sdp.sysname.as_deref(), Some("1-2"));
        assert_eq!(
            sdp.describe(),
            "15a2:0080 SE Blank 6ULL (bus 001 device 009)"
        );
        assert_eq!(d.iter().find(|d| d.vid == 0x03f0).unwrap().product, None);
        assert!(scan_sysfs(&root.join("missing")).is_empty());
    }

    #[test]
    fn classification() {
        let all = parse_lsusb(LSUSB);
        assert!(matches!(classify(&all), SdpScan::One(d) if d.dev == 7));
        let mut two = all.clone();
        two.push(UsbDevice {
            dev: 8,
            ..all[1].clone()
        });
        assert_eq!(classify(&two), SdpScan::Several(2));
        let hp: Vec<_> = all.iter().filter(|d| d.vid == 0x03f0).cloned().collect();
        assert_eq!(classify(&hp), SdpScan::HpOsOnly);
        assert_eq!(classify(&[]), SdpScan::Nothing);
    }
}
