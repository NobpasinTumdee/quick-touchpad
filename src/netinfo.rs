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

/// interface IPv4 ของเครื่อง (ใช้ตรวจ IP ต้นทาง / Host)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iface {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    /// adapter เสมือน (WSL / Hyper-V / Docker / VirtualBox / VMware)
    pub is_virtual: bool,
}

impl Iface {
    fn contains(&self, ip: Ipv4Addr) -> bool {
        in_cidr(ip, self.ip.octets(), u32::from(self.prefix.min(32)))
    }
}

/// interface IPv4 ทั้งหมดที่ใช้งานอยู่ (รวม loopback)
pub fn list_ifaces() -> Vec<Iface> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    ifaces
        .into_iter()
        .filter(|i| i.oper_status != if_addrs::IfOperStatus::Down)
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(Iface {
                ip: v4.ip,
                prefix: v4.prefixlen,
                is_virtual: is_virtual_adapter(&i.name),
            }),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect()
}

fn to_v4(ip: IpAddr) -> Option<Ipv4Addr> {
    match ip {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) if v6.is_loopback() => Some(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
    }
}

fn is_private_range(v4: Ipv4Addr) -> bool {
    in_cidr(v4, [10, 0, 0, 0], 8)
        || in_cidr(v4, [172, 16, 0, 0], 12)
        || in_cidr(v4, [192, 168, 0, 0], 16)
        || in_cidr(v4, [100, 64, 0, 0], 10)
        || in_cidr(v4, [169, 254, 0, 0], 16)
}

/// IP ต้นทางนี้เชื่อมต่อได้ไหม (ด่านแรกของทุก request)
///
/// - loopback ผ่าน (local API ต้องใช้ — `/ws`/`/audio`/การจับคู่ถูกกันอีกชั้นด้วย [`is_local_source`])
/// - ต้องเป็นช่วง private **และ** อยู่ใน subnet ของ interface ใด interface หนึ่ง (on-link — S28)
/// - `100.64/10` (Tailscale/CGNAT): ผ่านเฉพาะเมื่อเครื่องมี interface ในช่วงนั้นเอง
/// - เครื่องมี interface แบบ /32 (VPN แบบ point-to-point เช่น WireGuard บางแบบ) → ผ่อนเป็นแค่ "ช่วง private"
/// - `allow_public` (data.json) → ผ่านทั้งหมด
pub fn is_allowed_source(ip: IpAddr, ifaces: &[Iface], allow_public: bool) -> bool {
    if allow_public {
        return true;
    }
    let Some(v4) = to_v4(ip) else { return false };
    if v4.is_loopback() {
        return true;
    }
    if !is_private_range(v4) {
        return false;
    }
    let cgnat = |a: Ipv4Addr| in_cidr(a, [100, 64, 0, 0], 10);
    let real = ifaces.iter().filter(|i| !i.ip.is_loopback());
    for i in real {
        if i.contains(v4) || (cgnat(v4) && cgnat(i.ip)) {
            return true;
        }
        if i.prefix >= 32 && !cgnat(v4) {
            return true;
        }
    }
    false
}

/// IP ต้นทางมาจากเครื่องนี้เอง (loopback / IP ของเครื่อง) หรือจาก VM/คอนเทนเนอร์บนเครื่องนี้
/// (subnet ของ adapter เสมือน) — ใช้ปฏิเสธ `/ws`, `/audio`, การจับคู่ (S6, S27)
pub fn is_local_source(ip: IpAddr, ifaces: &[Iface]) -> bool {
    let Some(v4) = to_v4(ip) else { return false };
    v4.is_loopback()
        || ifaces
            .iter()
            .any(|i| i.ip == v4 || (i.is_virtual && i.contains(v4)))
}

/// cache ของ [`list_ifaces`] — อ่านใหม่อย่างมากทุก `max_age` (ถูกเรียกทุก request)
pub struct IfaceCache {
    inner: std::sync::Mutex<(Option<std::time::Instant>, Vec<Iface>)>,
    source: fn() -> Vec<Iface>,
}

impl IfaceCache {
    pub fn new() -> Self {
        Self::with_source(list_ifaces)
    }

    /// แหล่งข้อมูลอื่น (เทสต์)
    pub fn with_source(source: fn() -> Vec<Iface>) -> Self {
        Self {
            inner: std::sync::Mutex::new((None, Vec::new())),
            source,
        }
    }

    /// รายการ interface (อ่านใหม่ถ้าเก่ากว่า `max_age`)
    pub fn get(&self, max_age: std::time::Duration) -> Vec<Iface> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.0.is_none_or(|t| t.elapsed() >= max_age) {
            g.1 = (self.source)();
            g.0 = Some(std::time::Instant::now());
        }
        g.1.clone()
    }
}

impl Default for IfaceCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn iface(ip: &str, prefix: u8, is_virtual: bool) -> Iface {
        Iface {
            ip: ip.parse().unwrap(),
            prefix,
            is_virtual,
        }
    }

    fn home() -> Vec<Iface> {
        vec![
            iface("127.0.0.1", 8, false),
            iface("192.168.1.10", 24, false),
            iface("172.20.0.1", 20, true), // vEthernet (WSL)
        ]
    }

    #[test]
    fn on_link_private_sources_only() {
        let f = home();
        for s in [
            "192.168.1.5",
            "192.168.1.254",
            "127.0.0.1",
            "::1",
            "::ffff:192.168.1.5",
        ] {
            assert!(is_allowed_source(ip(s), &f, false), "{s} ควรผ่าน");
        }
        for s in [
            "192.168.2.5", // private แต่ไม่ใช่ subnet ของเรา
            "10.0.0.1",
            "100.64.0.1", // CGNAT ของ ISP — เครื่องไม่มี interface Tailscale
            "8.8.8.8",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_allowed_source(ip(s), &f, false), "{s} ต้องถูกปฏิเสธ");
            assert!(
                is_allowed_source(ip(s), &f, true),
                "{s} ผ่านเมื่อ allow_public"
            );
        }
    }

    #[test]
    fn tailscale_and_point_to_point_vpn() {
        let mut f = home();
        f.push(iface("100.101.102.103", 32, false)); // Tailscale ตั้ง /32
        assert!(is_allowed_source(ip("100.80.1.2"), &f, false));
        let mut f = home();
        f.push(iface("10.8.0.2", 32, false)); // WireGuard /32
        assert!(is_allowed_source(ip("10.8.0.1"), &f, false));
        assert!(
            !is_allowed_source(ip("100.80.1.2"), &f, false),
            "CGNAT ยังต้องมี interface ในช่วงนั้น"
        );
        assert!(!is_allowed_source(ip("8.8.8.8"), &f, false));
    }

    #[test]
    fn local_sources() {
        let f = home();
        assert!(is_local_source(ip("127.0.0.1"), &f));
        assert!(is_local_source(ip("127.5.5.5"), &f));
        assert!(is_local_source(ip("::1"), &f));
        assert!(is_local_source(ip("192.168.1.10"), &f), "IP ของเครื่องเอง");
        assert!(
            is_local_source(ip("172.20.5.9"), &f),
            "WSL/Hyper-V บนเครื่องนี้ (S27)"
        );
        assert!(!is_local_source(ip("192.168.1.5"), &f), "มือถือใน LAN");
    }

    #[test]
    fn iface_cache_refreshes_by_age() {
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn src() -> Vec<Iface> {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![]
        }
        let c = IfaceCache::with_source(src);
        c.get(std::time::Duration::from_secs(60));
        c.get(std::time::Duration::from_secs(60));
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
        c.get(std::time::Duration::ZERO);
        assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 2);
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

/// ข้อมูลเพิ่มของ adapter (ชื่อ adapter → ค่า) — GUI ใช้เตือน
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdapterFlags {
    /// ได้ IP จาก DHCP (IP อาจเปลี่ยน → bookmark ใช้ไม่ได้)
    pub dhcp: bool,
    /// Windows ตั้งเครือข่ายเป็น "สาธารณะ" (firewall rule แบบ Private ไม่เปิดให้)
    pub public: bool,
}

/// แปลงผลของ PowerShell (JSON) → ชื่อ adapter → flags (pure — มีเทสต์)
///
/// รูปแบบ: `{"p":[{"InterfaceAlias":"Wi-Fi","NetworkCategory":0}], "d":[{"InterfaceAlias":"Wi-Fi","Dhcp":1}]}`
/// (`NetworkCategory` 0 = Public, 1 = Private, 2 = Domain; `Dhcp` 0 = Disabled, 1 = Enabled — PowerShell อาจให้
/// เป็น object เดี่ยวแทน array ถ้ามีรายการเดียว)
pub fn parse_adapter_flags(json: &str) -> std::collections::HashMap<String, AdapterFlags> {
    use serde_json::Value;
    let mut out: std::collections::HashMap<String, AdapterFlags> = Default::default();
    let Ok(v) = serde_json::from_str::<Value>(json.trim_start_matches('\u{feff}')) else {
        return out;
    };
    let list = |key: &str| -> Vec<Value> {
        match v.get(key) {
            Some(Value::Array(a)) => a.clone(),
            Some(o @ Value::Object(_)) => vec![o.clone()],
            _ => Vec::new(),
        }
    };
    let num = |o: &Value, k: &str| -> Option<i64> {
        match o.get(k)? {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => match s.as_str() {
                "Public" | "Disabled" => Some(0),
                "Private" | "Enabled" => Some(1),
                "DomainAuthenticated" => Some(2),
                _ => None,
            },
            _ => None,
        }
    };
    for p in list("p") {
        if let (Some(Value::String(alias)), Some(cat)) =
            (p.get("InterfaceAlias"), num(&p, "NetworkCategory"))
        {
            out.entry(alias.clone()).or_default().public = cat == 0;
        }
    }
    for d in list("d") {
        if let (Some(Value::String(alias)), Some(dhcp)) = (d.get("InterfaceAlias"), num(&d, "Dhcp"))
        {
            out.entry(alias.clone()).or_default().dhcp = dhcp == 1;
        }
    }
    out
}

/// อ่าน DHCP / ประเภทเครือข่ายของทุก adapter (Windows: PowerShell ~0.5–1 s — เรียกเฉพาะตอนมีหน้าต่าง)
pub fn probe_adapter_flags() -> std::collections::HashMap<String, AdapterFlags> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        // SAFETY: buffer ขนาดตามที่บอก
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Default::default();
        }
        // path เต็มจาก System32 — ไม่พึ่ง PATH
        let ps = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe");
        let script = "$ErrorActionPreference='SilentlyContinue';\
            @{p=@(Get-NetConnectionProfile | Select-Object InterfaceAlias,@{n='NetworkCategory';e={[int]$_.NetworkCategory}});\
              d=@(Get-NetIPInterface -AddressFamily IPv4 | Select-Object InterfaceAlias,@{n='Dhcp';e={[int]$_.Dhcp}})} \
            | ConvertTo-Json -Compress -Depth 3";
        let out = std::process::Command::new(ps)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        match out {
            Ok(o) if o.status.success() => parse_adapter_flags(&String::from_utf8_lossy(&o.stdout)),
            _ => Default::default(),
        }
    }
    #[cfg(not(windows))]
    {
        Default::default()
    }
}

/// `<ชื่อเครื่อง>.local` resolve ได้เป็น IP ของเราไหม (ทดลอง — ใช้ resolver ของ OS)
pub fn probe_mdns(pc_name: &str, ours: &[NetAddr]) -> bool {
    use std::net::ToSocketAddrs;
    if pc_name.is_empty()
        || !pc_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return false;
    }
    let Ok(addrs) = (format!("{pc_name}.local"), 0).to_socket_addrs() else {
        return false;
    };
    addrs.into_iter().any(|a| match a.ip() {
        std::net::IpAddr::V4(v4) => ours.iter().any(|o| o.ip == v4),
        _ => false,
    })
}

#[cfg(test)]
mod adapter_tests {
    use super::*;

    #[test]
    fn parses_powershell_json() {
        let j = r#"{"p":[{"InterfaceAlias":"Wi-Fi","NetworkCategory":0},{"InterfaceAlias":"Ethernet","NetworkCategory":1}],
                    "d":{"InterfaceAlias":"Wi-Fi","Dhcp":1}}"#;
        let m = parse_adapter_flags(j);
        assert_eq!(
            m["Wi-Fi"],
            AdapterFlags {
                dhcp: true,
                public: true
            }
        );
        assert_eq!(
            m["Ethernet"],
            AdapterFlags {
                dhcp: false,
                public: false
            }
        );
        assert!(parse_adapter_flags("garbage").is_empty());
        let s = parse_adapter_flags(r#"{"p":{"InterfaceAlias":"X","NetworkCategory":"Public"}}"#);
        assert!(s["X"].public);
    }

    #[test]
    fn mdns_rejects_odd_names() {
        assert!(!probe_mdns("", &[]));
        assert!(!probe_mdns("a b", &[]));
        assert!(!probe_mdns("evil.example", &[]));
    }
}

#[cfg(test)]
mod real_probe {
    /// `cargo test -- --ignored probe_real` — ดูผลจริงของเครื่องนี้
    #[test]
    #[ignore]
    fn probe_real_adapters() {
        let list = super::list_ipv4();
        let flags = super::probe_adapter_flags();
        for a in &list {
            println!("{} {:?} -> {:?}", a.ip, a.adapter, flags.get(&a.adapter));
        }
        println!("all flags: {flags:?}");
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        println!("mdns {name}.local -> {}", super::probe_mdns(&name, &list));
    }
}
