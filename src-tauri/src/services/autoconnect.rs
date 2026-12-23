//! 已连接过的设备自动连接：决定「连谁、用哪个地址、什么时候重试」，以及发现列表中隐藏哪些设备。
//! 这里只有纯逻辑，不访问网络；定时执行与实际连接由 [`super::discovery::DiscoveryService`] 负责。
//!
//! 「连接过」以设备记录（devices 表）为准：设备成功上线后写入，用户移除设备时删除，
//! 因此移除后不会再自动连接，并会重新出现在发现列表中。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::devices::Connection;
use super::discovery::Discovered;
use crate::domain::KnownDevice;

/// 设备离线多久后开始尝试：adb 会自动连接已配对的无线调试设备，先让它完成，避免同一设备连出两条；
/// 也覆盖应用刚启动、在线设备列表和属性尚未读取完的时间
const GRACE: Duration = Duration::from_secs(6);
/// 连接失败后的重试间隔：从 RETRY_MIN 开始翻倍，最长 RETRY_MAX。
/// 设备断电时往往来不及撤销 mDNS 广播，重新开机也不一定触发新事件，因此上限不宜过长
const RETRY_MIN: Duration = Duration::from_secs(10);
const RETRY_MAX: Duration = Duration::from_secs(60);

/// 一台待连接的设备及按优先级排列的地址
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub uid: String,
    pub addrs: Vec<String>,
}

/// 广播对应的已连接过的设备。uid 通常是序列号；读不到序列号的设备以连接地址作为 uid
fn known_of<'a>(d: &Discovered, known: &'a [KnownDevice]) -> Option<&'a KnownDevice> {
    let serial = d.device_serial()?;
    let addr = d.addr();
    known.iter().find(|k| k.uid == serial || k.uid == addr)
}

/// 当前在线的设备标识（含 USB）。属性尚未读取的连接没有 uid，由与之直接对应的广播补充
pub fn online_ids(items: &[Discovered], conns: &[Connection]) -> HashSet<String> {
    let mut ids: HashSet<String> = conns.iter().filter_map(|c| c.uid.clone()).collect();
    ids.extend(items.iter().filter(|d| d.is_active(conns)).filter_map(|d| d.device_serial().map(str::to_string)));
    ids
}

/// 列出连接过、当前不在线（USB 在线也算在线）的设备及其可用地址。
/// - 有广播时用广播地址，设备换了 IP 也能连上；依次为上次使用的地址、无线调试、adb tcpip；
/// - 没有广播时退回上次的 ip:port；该地址若已由其他设备广播，说明 IP 已重新分配，不再使用；
/// - 跳过 adb 已有记录的地址（离线重试中、等待授权等），由 adb 自行处理。
///
/// `tracked`：adb 当前列出的全部 serial，不论状态。
pub fn candidates(
    known: &[KnownDevice],
    items: &[Discovered],
    conns: &[Connection],
    tracked: &HashSet<String>,
) -> Vec<Candidate> {
    let online = online_ids(items, conns);
    let mut out = Vec::new();
    for k in known.iter().filter(|k| !online.contains(&k.uid)) {
        let mut found: Vec<&Discovered> =
            items.iter().filter(|d| known_of(d, known).is_some_and(|x| x.uid == k.uid)).collect();
        found.sort_by_key(|d| (d.addr() != k.last_serial, d.kind != "connect", d.addr()));
        let mut addrs: Vec<String> = found.iter().map(|d| d.addr()).collect();
        if addrs.is_empty()
            && k.last_serial.parse::<SocketAddr>().is_ok()
            && !items.iter().any(|d| d.device_serial().is_some() && d.addr() == k.last_serial)
        {
            addrs.push(k.last_serial.clone());
        }
        // adb 正在处理其中任一地址时整台跳过，避免再从另一个端口连出一条
        if !addrs.is_empty() && !addrs.iter().any(|a| tracked.contains(a)) {
            out.push(Candidate { uid: k.uid.clone(), addrs });
        }
    }
    out
}

/// 从发现列表中去掉「连接过但未连接」的设备，它们由自动连接处理。以下情况仍然显示：
/// - 已连接，或只有 USB 在线（可以选择无线连接）；
/// - 序列号相同但另一台正在线（出厂序列号重复的不同设备）；
/// - 需要重新授权（`needs_auth`）：自动连接无法完成，要由用户处理；
/// - 自动连接失败过（`failing`，按设备 uid）：例如只用 USB 连过、从未配对无线调试的手机，
///   或配对已被撤销。无线调试会静默拒绝未配对的电脑，错误里没有授权字样，只能按失败判断，
///   需要显示出来，让用户点「连接」后转入配对；
/// - 配对广播。
pub fn hide_known(
    items: Vec<Discovered>,
    known: &[KnownDevice],
    online: &HashSet<String>,
    needs_auth: &HashSet<String>,
    failing: &HashSet<String>,
) -> Vec<Discovered> {
    items
        .into_iter()
        .filter(|d| {
            d.connected
                || needs_auth.contains(&d.addr())
                || known_of(d, known).map_or(true, |k| online.contains(&k.uid) || failing.contains(&k.uid))
        })
        .collect()
}
/* 旧逻辑：连接过就隐藏，只用 USB 连过的手机开启无线调试后，因未配对连不上，却在发现列表中看不到
pub fn hide_known(
    items: Vec<Discovered>,
    known: &[KnownDevice],
    online: &HashSet<String>,
    needs_auth: &HashSet<String>,
) -> Vec<Discovered> {
    items
        .into_iter()
        .filter(|d| {
            d.connected
                || needs_auth.contains(&d.addr())
                || known_of(d, known).map_or(true, |k| online.contains(&k.uid))
        })
        .collect()
}
*/

/// adb 的错误是否表示设备没有授权这台电脑
pub fn is_auth_error(msg: &str) -> bool {
    let msg = msg.to_ascii_lowercase();
    msg.contains("authenticate") || msg.contains("unauthorized")
}

/// 单台设备的重试进度
struct Retry {
    next: Instant,
    fails: u32,
    /// 正在连接，避免重复发起
    busy: bool,
}

/// 自动连接的运行状态，只保存在内存中
#[derive(Default)]
pub struct AutoConnectState {
    devices: HashMap<String, Retry>,
    /// 需要重新授权的地址：不再自动尝试，避免设备反复弹出授权窗口
    needs_auth: HashSet<String>,
}

impl AutoConnectState {
    /// 取出本轮应当连接的设备，并标记为连接中；调用方完成后必须调用 [`Self::finish`]
    pub fn take_due(&mut self, candidates: Vec<Candidate>, now: Instant) -> Vec<Candidate> {
        // 已上线或被移除的设备清除进度，下次离线时重新等待
        let ids: HashSet<&str> = candidates.iter().map(|c| c.uid.as_str()).collect();
        self.devices.retain(|uid, r| r.busy || ids.contains(uid.as_str()));

        let mut due = Vec::new();
        for mut c in candidates {
            c.addrs.retain(|a| !self.needs_auth.contains(a));
            if c.addrs.is_empty() {
                continue;
            }
            let r = self.devices.entry(c.uid.clone()).or_insert(Retry { next: now + GRACE, fails: 0, busy: false });
            if !r.busy && now >= r.next {
                r.busy = true;
                due.push(c);
            }
        }
        due
    }

    /// 记录一次连接的结果。成功后也等待一段时间，让设备列表和属性完成刷新
    pub fn finish(&mut self, uid: &str, ok: bool, now: Instant) {
        let Some(r) = self.devices.get_mut(uid) else { return };
        r.busy = false;
        if ok {
            r.fails = 0;
            r.next = now + GRACE;
        } else {
            r.next = now + RETRY_MIN.saturating_mul(1 << r.fails.min(8)).min(RETRY_MAX);
            r.fails += 1;
        }
    }

    pub fn mark_needs_auth(&mut self, addr: &str) {
        self.needs_auth.insert(addr.to_string());
    }

    /// 这些地址已成功连接，说明授权已恢复，之后掉线可继续自动连接
    pub fn clear_authorized(&mut self, conns: &[Connection]) {
        self.needs_auth.retain(|a| !conns.iter().any(|c| &c.serial == a));
    }

    pub fn needs_auth(&self) -> &HashSet<String> {
        &self.needs_auth
    }

    /// 自动连接至少失败过一次、仍未上线的设备 uid
    pub fn failing(&self) -> HashSet<String> {
        self.devices.iter().filter(|(_, r)| r.fails > 0).map(|(uid, _)| uid.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TV: &str = "0000A877E5AFDF50";
    const TV_ADDR: &str = "192.168.50.99:5555";

    fn known(uid: &str, last_serial: &str) -> KnownDevice {
        KnownDevice {
            uid: uid.into(),
            alias: String::new(),
            note: String::new(),
            model: String::new(),
            brand: String::new(),
            last_serial: last_serial.into(),
            last_seen: 0,
        }
    }

    fn item(name: &str, kind: &str, host: &str, port: u16) -> Discovered {
        Discovered {
            name: name.into(),
            kind: kind.into(),
            host: host.into(),
            port,
            source: "mdns".into(),
            connected: false,
            last_seen: 0,
        }
    }

    fn tv(host: &str) -> Discovered {
        item("adb-0000A877E5AFDF50", "legacy", host, 5555)
    }

    fn conn(serial: &str, uid: Option<&str>) -> Connection {
        Connection { serial: serial.into(), uid: uid.map(Into::into), host: None }
    }

    fn addrs(known: &[KnownDevice], items: &[Discovered], conns: &[Connection], tracked: &[&str]) -> Vec<Vec<String>> {
        let tracked = tracked.iter().map(|s| s.to_string()).collect();
        candidates(known, items, conns, &tracked).into_iter().map(|c| c.addrs).collect()
    }

    #[test]
    fn known_offline_device_is_connected() {
        let k = [known(TV, TV_ADDR)];
        // 问题场景；换了 IP 用新地址；没有广播时用上次的地址
        assert_eq!(addrs(&k, &[tv("192.168.50.99")], &[], &[]), [[TV_ADDR]]);
        assert_eq!(addrs(&k, &[tv("192.168.50.7")], &[], &[]), [["192.168.50.7:5555"]]);
        assert_eq!(addrs(&k, &[], &[], &[]), [[TV_ADDR]]);
        // 没连接过（或已移除）的设备不自动连接
        assert!(addrs(&[], &[tv("192.168.50.99")], &[], &[]).is_empty());
        // 没有网络地址的记录（USB、模拟器）无从连接
        assert!(addrs(&[known("u", "emulator-5554"), known("v", "USB123")], &[], &[], &[]).is_empty());
    }

    #[test]
    fn online_or_tracked_device_is_skipped() {
        let k = [known(TV, TV_ADDR)];
        let items = [tv("192.168.50.99")];
        assert!(addrs(&k, &items, &[conn(TV, Some(TV))], &[TV]).is_empty(), "USB 在线");
        assert!(addrs(&k, &items, &[conn(TV_ADDR, None)], &[TV_ADDR]).is_empty(), "已连接但属性未读取");
        assert!(addrs(&k, &items, &[], &[TV_ADDR]).is_empty(), "adb 正在重试或等待授权");
    }

    #[test]
    fn address_priority_and_reassigned_ip() {
        let phone = [
            item("adb-67e65ee2", "legacy", "192.168.50.165", 5555),
            item("adb-67e65ee2-tJPvkx", "connect", "192.168.50.165", 41899),
        ];
        let tls = "192.168.50.165:41899".to_string();
        let tcp = "192.168.50.165:5555".to_string();
        assert_eq!(addrs(&[known("67e65ee2", "x")], &phone, &[], &[]), [[tls.clone(), tcp.clone()]]);
        assert_eq!(addrs(&[known("67e65ee2", &tcp)], &phone, &[], &[]), [[tcp, tls]]);
        // 上次的地址现在由另一台设备广播：IP 已重新分配，不能连错设备
        assert!(addrs(&[known("gone", TV_ADDR)], &[tv("192.168.50.99")], &[], &[]).is_empty());
    }

    #[test]
    fn discovery_hides_known_but_unconnected() {
        let k = [known(TV, TV_ADDR)];
        let none = HashSet::new();
        let online = HashSet::from([TV.to_string()]);
        let auth = HashSet::from([TV_ADDR.to_string()]);
        let show = |items: Vec<Discovered>, known: &[KnownDevice], on: &HashSet<String>, auth: &HashSet<String>| {
            hide_known(items, known, on, auth, &HashSet::new()).len()
        };
        assert_eq!(show(vec![tv("192.168.50.99")], &k, &none, &none), 0, "连接过但未连接");
        assert_eq!(show(vec![tv("192.168.50.99")], &[], &none, &none), 1, "新设备");
        assert_eq!(show(vec![tv("192.168.50.99")], &k, &none, &auth), 1, "需要重新授权");
        assert_eq!(show(vec![tv("192.168.50.99")], &k, &online, &none), 1, "USB 在线或序列号重复");
        assert_eq!(show(vec![item("adb-0000A877E5AFDF50", "pairing", "h", 1)], &k, &none, &none), 1, "配对广播");
        let mut connected = tv("192.168.50.99");
        connected.connected = true;
        assert_eq!(show(vec![connected], &k, &none, &none), 1, "已连接");
    }

    #[test]
    fn discovery_shows_known_device_after_auto_connect_fails() {
        // 问题场景：手机只用 USB 连过，开启无线调试但未配对，自动连接一直失败
        const PHONE: &str = "67e65ee2";
        let k = [known(PHONE, PHONE)];
        let tls = || vec![item("adb-67e65ee2-tJPvkx", "connect", "192.168.50.165", 41899)];
        let none = HashSet::new();
        let c = || vec![Candidate { uid: PHONE.into(), addrs: vec!["192.168.50.165:41899".into()] }];
        let mut st = AutoConnectState::default();
        let t0 = Instant::now();
        st.take_due(c(), t0);
        assert_eq!(st.take_due(c(), t0 + GRACE).len(), 1);
        assert_eq!(hide_known(tls(), &k, &none, &none, &st.failing()).len(), 0, "首次自动连接未结束前隐藏");
        st.finish(PHONE, false, t0 + GRACE);
        assert_eq!(hide_known(tls(), &k, &none, &none, &st.failing()).len(), 1, "失败后显示");
        // 上线后清除失败记录，再次离线时重新先由自动连接处理
        st.take_due(Vec::new(), t0 + GRACE);
        assert!(st.failing().is_empty());
    }

    #[test]
    fn retry_waits_backs_off_and_never_overlaps() {
        let t0 = Instant::now();
        let c = || vec![Candidate { uid: TV.into(), addrs: vec![TV_ADDR.into()] }];
        let mut st = AutoConnectState::default();
        assert!(st.take_due(c(), t0).is_empty(), "先等待 adb 自动连接");
        let mut t = t0 + GRACE;
        for wait in [10, 20, 40, 60, 60] {
            assert_eq!(st.take_due(c(), t).len(), 1);
            assert!(st.take_due(c(), t + RETRY_MAX).is_empty(), "连接中不重复发起");
            st.finish(TV, false, t);
            t += Duration::from_secs(wait);
            assert!(st.take_due(c(), t - Duration::from_millis(1)).is_empty());
        }
        // 上线后清除进度，再次离线重新等待
        assert!(st.take_due(Vec::new(), t).is_empty());
        assert!(st.take_due(c(), t).is_empty());
        assert_eq!(st.take_due(c(), t + GRACE).len(), 1);
    }

    #[test]
    fn auth_failure_stops_until_reauthorized() {
        assert!(is_auth_error("failed to authenticate to 192.168.50.99:5555"));
        assert!(!is_auth_error("failed to connect to '192.168.50.99:5555': Connection refused"));
        let t = Instant::now();
        let c = || vec![Candidate { uid: TV.into(), addrs: vec![TV_ADDR.into()] }];
        let mut st = AutoConnectState::default();
        st.mark_needs_auth(TV_ADDR);
        st.take_due(c(), t);
        assert!(st.take_due(c(), t + RETRY_MAX).is_empty());
        st.clear_authorized(&[conn(TV_ADDR, Some(TV))]);
        assert!(st.needs_auth().is_empty());
        st.take_due(c(), t);
        assert_eq!(st.take_due(c(), t + GRACE).len(), 1);
    }
}
