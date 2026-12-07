//! ข้อมูลเครือข่าย: รายการ IPv4 ของเครื่อง (เรียงลำดับสำหรับ dropdown) และตัวกรอง IP ต้นทาง

use std::net::{IpAddr, Ipv4Addr};

/// ประเภทของ IP (ใช้เรียงลำดับและติดป้าย)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NetKind {
    /// 192.168.0.0/16 — Wi-Fi บ้านส่วนใหญ่
    Home,
    /// 10.0.0.0/8
    Private10,
    /// 172.16.0.0/12
    Private172,
    /// 100.64.0.0/10 — Tailscale / CGNAT (ติดป้าย "VPN")
    Vpn,
    /// อื่นๆ (เช่น IP public)
    Other,
    /// 169.254.0.0/16 — แสดงเฉพาะตอนไม่มี IP อื่น
    LinkLocal,
}

/// IPv4 หนึ่งตัวของเครื่อง
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetAddr {
    pub ip: Ipv4Addr,
    pub adapter: String,
    pub kind: NetKind,
    /// adapter เสมือน (vEthernet / VirtualBox / VMware / WSL / Docker) → อยู่ท้ายสุด
    pub is_virtual: bool,
}

impl NetAddr {
    /// เป็น VPN (100.64/10) ไหม — GUI ใช้ติดป้าย
    pub fn is_vpn(&self) -> bool {
        self.kind == NetKind::Vpn
    }
}

fn in_cidr(ip: Ipv4Addr, net: [u8; 4], prefix: u32) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(ip) & mask) == (u32::from(Ipv4Addr::from(net)) & mask)
}

/// จัดประเภท IPv4 (loopback คืน `None`)
pub fn classify(ip: Ipv4Addr) -> Option<NetKind> {
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else if in_cidr(ip, [192, 168, 0, 0], 16) {
        Some(NetKind::Home)
    } else if in_cidr(ip, [10, 0, 0, 0], 8) {
        Some(NetKind::Private10)
    } else if in_cidr(ip, [172, 16, 0, 0], 12) {
        Some(NetKind::Private172)
    } else if in_cidr(ip, [100, 64, 0, 0], 10) {
        Some(NetKind::Vpn)
    } else if in_cidr(ip, [169, 254, 0, 0], 16) {
        Some(NetKind::LinkLocal)
    } else {
        Some(NetKind::Other)
    }
}

const VIRTUAL_ADAPTER_MARKERS: &[&str] = &["vethernet", "virtualbox", "vmware", "wsl", "docker"];

/// ชื่อ adapter นี้เป็น adapter เสมือนไหม
pub fn is_virtual_adapter(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    VIRTUAL_ADAPTER_MARKERS.iter().any(|m| n.contains(m))
}

/// เรียงและกรองรายการ (pure — มีเทสต์)
///
/// ลำดับ: 192.168 → 10 → 172.16/12 → 100.64/10 (VPN) → อื่นๆ → adapter เสมือน,
/// ไม่แสดง loopback, 169.254 แสดงเฉพาะเมื่อไม่มี IP อื่นเลย, ตัด IP ซ้ำ
pub fn sort_addrs(raw: impl IntoIterator<Item = (String, Ipv4Addr)>) -> Vec<NetAddr> {
    let mut list: Vec<NetAddr> = Vec::new();
    for (adapter, ip) in raw {
        let Some(kind) = classify(ip) else { continue };
        if list.iter().any(|a| a.ip == ip) {
            continue;
        }
        let is_virtual = is_virtual_adapter(&adapter);
        list.push(NetAddr {
            ip,
            adapter,
            kind,
            is_virtual,
        });
    }
    if list.iter().any(|a| a.kind != NetKind::LinkLocal) {
        list.retain(|a| a.kind != NetKind::LinkLocal);
    }
    list.sort_by_key(|a| (a.is_virtual, a.kind));
    list
}

/// IPv4 ทั้งหมดของเครื่อง เรียงแล้ว (ถ้าอ่านไม่ได้ → รายการว่าง)
pub fn list_ipv4() -> Vec<NetAddr> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    sort_addrs(ifaces.into_iter().filter_map(|i| {
        if i.oper_status == if_addrs::IfOperStatus::Down {
            return None;
        }
        match i.addr {
            if_addrs::IfAddr::V4(v4) => Some((i.name, v4.ip)),
            if_addrs::IfAddr::V6(_) => None,
        }
    }))
}

/// เลือก IP ที่จะแสดง: ตัวที่ผู้ใช้เลือกไว้ (ถ้ายังมีอยู่) ไม่งั้นตัวแรกของรายการ
pub fn choose<'a>(list: &'a [NetAddr], preferred: Option<&str>) -> Option<&'a NetAddr> {
    preferred
        .and_then(|p| list.iter().find(|a| a.ip.to_string() == p))
        .or_else(|| list.first())
}

/// IP ต้นทางนี้เชื่อมต่อได้ไหม (private / loopback / CGNAT-VPN / link-local; public ต้องเปิด `allow_public`)
pub fn is_allowed_source(ip: IpAddr, allow_public: bool) -> bool {
    if allow_public {
        return true;
    }
    let v4 = match ip {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            match v6.to_ipv4_mapped() {
                Some(v4) => v4,
                None => return false,
            }
        }
    };
    in_cidr(v4, [127, 0, 0, 0], 8)
        || in_cidr(v4, [10, 0, 0, 0], 8)
        || in_cidr(v4, [172, 16, 0, 0], 12)
        || in_cidr(v4, [192, 168, 0, 0], 16)
        || in_cidr(v4, [100, 64, 0, 0], 10)
        || in_cidr(v4, [169, 254, 0, 0], 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn allowed_ranges() {
        for s in [
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "192.168.255.255",
            "100.64.0.1",
            "100.127.255.255",
            "169.254.1.1",
            "::1",
            "::ffff:192.168.1.5",
        ] {
            assert!(is_allowed_source(ip(s), false), "{s} ควรผ่าน");
        }
    }

    #[test]
    fn public_ips_rejected() {
        for s in [
            "8.8.8.8",
            "1.1.1.1",
            "172.15.255.255",
            "172.32.0.0",
            "100.63.255.255",
            "100.128.0.0",
            "192.169.0.1",
            "11.0.0.1",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_allowed_source(ip(s), false), "{s} ต้องถูกปฏิเสธ");
            assert!(is_allowed_source(ip(s), true), "{s} ผ่านเมื่อ allow_public");
        }
    }

    fn raw(items: &[(&str, &str)]) -> Vec<(String, Ipv4Addr)> {
        items
            .iter()
            .map(|(n, i)| (n.to_string(), i.parse().unwrap()))
            .collect()
    }

    #[test]
    fn sort_order() {
        let list = sort_addrs(raw(&[
            ("vEthernet (WSL)", "172.20.0.1"),
            ("Tailscale", "100.101.102.103"),
            ("Public", "203.0.113.5"),
            ("Ethernet 2", "172.16.5.5"),
            ("Corp", "10.1.2.3"),
            ("Loopback", "127.0.0.1"),
            ("Wi-Fi", "192.168.1.10"),
            ("APIPA", "169.254.3.3"),
            ("VirtualBox Host-Only", "192.168.56.1"),
        ]));
        let ips: Vec<String> = list.iter().map(|a| a.ip.to_string()).collect();
        assert_eq!(
            ips,
            [
                "192.168.1.10",
                "10.1.2.3",
                "172.16.5.5",
                "100.101.102.103",
                "203.0.113.5",
                "192.168.56.1",
                "172.20.0.1",
            ]
        );
        assert!(list[3].is_vpn());
        assert!(list[5].is_virtual && list[6].is_virtual);
    }

    #[test]
    fn link_local_only_when_alone() {
        let list = sort_addrs(raw(&[("Loopback", "127.0.0.1"), ("APIPA", "169.254.3.3")]));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].kind, NetKind::LinkLocal);
        assert!(sort_addrs(raw(&[("Loopback", "127.0.0.1")])).is_empty());
    }

    #[test]
    fn choose_preferred_or_first() {
        let list = sort_addrs(raw(&[
            ("Wi-Fi", "192.168.1.10"),
            ("Tailscale", "100.64.0.5"),
        ]));
        assert_eq!(
            choose(&list, Some("100.64.0.5")).unwrap().ip.to_string(),
            "100.64.0.5"
        );
        assert_eq!(
            choose(&list, Some("1.2.3.4")).unwrap().ip.to_string(),
            "192.168.1.10"
        );
        assert_eq!(choose(&list, None).unwrap().ip.to_string(), "192.168.1.10");
        assert!(choose(&[], None).is_none());
    }
}
