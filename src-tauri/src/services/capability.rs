//! 设备能力画像：同一功能在不同设备上可能有多种实现策略（如截图走原始帧 + gzip 还是设备端 PNG），
//! 这里负责「按设备选择策略」：
//! 1. **版本先验**：没有历史记录时，按设备 SDK 预测各策略的尝试顺序；
//! 2. **经验修正**：每次执行把成败写回 `device_capabilities`，之后优先已知成功的策略、跳过已知失败的策略；
//! 3. **自动重新探测**：设备系统升级（SDK 变化）或失败记录超过重试期后，重新按先验尝试。
//!
//! 新功能接入只需在 [`Capability`] 中增加一个能力及其先验，调用方按 `plan → 依次尝试 → report` 使用。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::devices::DeviceService;
use crate::domain::{CapabilityRecord, CapabilityRepository};

/// 已知失败的策略在多久后允许重新探测（假定 7 天：兼顾系统 OTA 未改 SDK、临时环境问题等情况）
const FAILED_RETRY_SECS: i64 = 7 * 24 * 3600;
/// 错误信息入库长度上限
const MAX_ERROR_LEN: usize = 300;

/// 截图策略键
pub mod screencap_strategy {
    /// `screencap | gzip -1` 原始帧，电脑端解码（设备 CPU 开销小）
    pub const RAW_GZIP: &str = "raw_gzip";
    /// 设备端 `screencap -p` 直接输出 PNG（兼容性最好、设备 CPU 开销大）
    pub const PNG: &str = "png";
}

/// 需要按设备选择策略的能力
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    Screencap,
}

impl Capability {
    /// 入库的能力键，确定后不可修改
    pub fn key(self) -> &'static str {
        match self {
            Capability::Screencap => "screencap",
        }
    }

    /// 版本先验：按 SDK 给出各策略的尝试顺序，必须包含该能力的全部策略。
    fn prior(self, sdk: Option<u32>) -> Vec<&'static str> {
        use screencap_strategy::*;
        match self {
            // toybox 自 Android 7（SDK 24）前后普遍带 gzip（假定）；更老或无 gzip 的设备先走 PNG，未知版本按新设备处理
            Capability::Screencap => match sdk {
                Some(v) if v < 24 => vec![PNG, RAW_GZIP],
                _ => vec![RAW_GZIP, PNG],
            },
        }
    }
}

/// 一次执行的策略计划：按顺序尝试，每个策略的结果通过 [`CapabilityService::report`] 回写
pub struct Plan {
    pub capability: Capability,
    pub strategies: Vec<&'static str>,
    /// 缓存键：有 uid 时为 uid（并持久化），否则为 `serial:<serial>`（仅本次运行内有效）
    key: String,
    persist: bool,
    sdk: u32,
}

pub struct CapabilityService {
    repo: Arc<dyn CapabilityRepository>,
    devices: Arc<DeviceService>,
    /// (缓存键, 能力) → 记录；截图轮询频繁，避免每次查库
    cache: Mutex<HashMap<(String, Capability), Vec<CapabilityRecord>>>,
}

impl CapabilityService {
    pub fn new(repo: Arc<dyn CapabilityRepository>, devices: Arc<DeviceService>) -> Self {
        Self { repo, devices, cache: Mutex::new(HashMap::new()) }
    }

    /// 生成某设备某能力的策略尝试顺序
    pub async fn plan(&self, serial: &str, capability: Capability) -> Plan {
        let (uid, sdk) = self.devices.identity_of(serial).await;
        let (key, persist) = match uid {
            Some(u) => (u, true),
            None => (format!("serial:{serial}"), false),
        };
        let records = self.records(&key, capability, persist);
        let strategies = order(&capability.prior(sdk), &records, sdk.unwrap_or(0), now());
        Plan { capability, strategies, key, persist, sdk: sdk.unwrap_or(0) }
    }

    /// 回写某策略的结果。`Err` 只应传入「该设备不支持此策略」类错误；
    /// 离线、超时等临时故障不要上报，以免把可用策略误标为失败。
    pub fn report(&self, plan: &Plan, strategy: &'static str, result: Result<(), &str>) {
        let mut cache = self.cache.lock().expect("capability cache lock");
        let list = cache.entry((plan.key.clone(), plan.capability)).or_default();
        let prev = list.iter().position(|r| r.strategy == strategy);
        let rec = match (result, prev.map(|i| &list[i])) {
            // 已记录为成功且版本未变：不重复写库（截图轮询每轮都会成功）
            (Ok(()), Some(p)) if p.ok && p.sdk == plan.sdk => return,
            (Ok(()), _) => CapabilityRecord {
                uid: plan.key.clone(),
                capability: plan.capability.key().into(),
                strategy: strategy.into(),
                ok: true,
                sdk: plan.sdk,
                fail_count: 0,
                last_error: String::new(),
                updated_at: now(),
            },
            (Err(e), p) => CapabilityRecord {
                uid: plan.key.clone(),
                capability: plan.capability.key().into(),
                strategy: strategy.into(),
                ok: false,
                sdk: plan.sdk,
                fail_count: p.filter(|p| !p.ok).map_or(0, |p| p.fail_count) + 1,
                last_error: e.chars().take(MAX_ERROR_LEN).collect(),
                updated_at: now(),
            },
        };
        tracing::info!(
            "设备能力[{}] {} 策略 {} → {}{}",
            plan.key,
            plan.capability.key(),
            strategy,
            if rec.ok { "可用" } else { "不可用" },
            if rec.ok { String::new() } else { format!("：{}", rec.last_error) }
        );
        if plan.persist {
            if let Err(e) = self.repo.upsert_capability(&rec) {
                tracing::warn!("写入设备能力记录失败: {e}");
            }
        }
        match prev {
            Some(i) => list[i] = rec,
            None => list.push(rec),
        }
    }

    fn records(&self, key: &str, capability: Capability, persist: bool) -> Vec<CapabilityRecord> {
        let mut cache = self.cache.lock().expect("capability cache lock");
        cache
            .entry((key.to_string(), capability))
            .or_insert_with(|| {
                if !persist {
                    return Vec::new();
                }
                self.repo.list_capabilities(key, capability.key()).unwrap_or_else(|e| {
                    tracing::warn!("读取设备能力记录失败: {e}");
                    Vec::new()
                })
            })
            .clone()
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 计算尝试顺序（纯函数，便于测试）：
/// 1. 当前版本下已知成功的策略，最近成功的在前；
/// 2. 未探测过、版本已变化、或失败已超过重试期的策略，按先验顺序；
/// 3. 仍在失败期内的策略放最后兜底，保证计划永远不为空。
/// `sdk` 为 0 表示版本未知，此时不因版本差异作废记录。
fn order(prior: &[&'static str], records: &[CapabilityRecord], sdk: u32, now: i64) -> Vec<&'static str> {
    let valid = |r: &&CapabilityRecord| sdk == 0 || r.sdk == 0 || r.sdk == sdk;
    let find = |s: &str| records.iter().find(|r| r.strategy == s).filter(valid);

    let mut ok: Vec<(&'static str, i64)> =
        prior.iter().filter_map(|&s| find(s).filter(|r| r.ok).map(|r| (s, r.updated_at))).collect();
    ok.sort_by(|a, b| b.1.cmp(&a.1));
    let failing = |s: &str| find(s).is_some_and(|r| !r.ok && now - r.updated_at < FAILED_RETRY_SECS);
    let mut out: Vec<&'static str> = ok.into_iter().map(|(s, _)| s).collect();
    let untried: Vec<&'static str> = prior.iter().copied().filter(|&s| !out.contains(&s) && !failing(s)).collect();
    out.extend(untried);
    out.extend(prior.iter().copied().filter(|&s| failing(s)));
    out
}

#[cfg(test)]
mod tests {
    use super::screencap_strategy::*;
    use super::*;

    fn rec(strategy: &str, ok: bool, sdk: u32, at: i64) -> CapabilityRecord {
        CapabilityRecord {
            uid: "u".into(),
            capability: "screencap".into(),
            strategy: strategy.into(),
            ok,
            sdk,
            fail_count: u32::from(!ok),
            last_error: String::new(),
            updated_at: at,
        }
    }

    #[test]
    fn prior_by_sdk() {
        assert_eq!(Capability::Screencap.prior(Some(29)), vec![RAW_GZIP, PNG]);
        assert_eq!(Capability::Screencap.prior(Some(22)), vec![PNG, RAW_GZIP]);
        assert_eq!(Capability::Screencap.prior(None), vec![RAW_GZIP, PNG]);
    }

    #[test]
    fn learned_failure_switches_to_working_strategy() {
        let prior = [RAW_GZIP, PNG];
        // 无记录：按先验
        assert_eq!(order(&prior, &[], 29, 100), vec![RAW_GZIP, PNG]);
        // A 失败、B 成功：之后直接走 B，A 留作兜底
        let recs = [rec(RAW_GZIP, false, 29, 100), rec(PNG, true, 29, 100)];
        assert_eq!(order(&prior, &recs, 29, 200), vec![PNG, RAW_GZIP]);
        // 仅 A 失败（B 未探测）：先试 B
        assert_eq!(order(&prior, &recs[..1], 29, 200), vec![PNG, RAW_GZIP]);
    }

    #[test]
    fn reprobe_after_sdk_change_or_retry_window() {
        let prior = [RAW_GZIP, PNG];
        let recs = [rec(RAW_GZIP, false, 29, 100), rec(PNG, true, 29, 100)];
        // 系统升级到 30：旧结论作废，回到先验
        assert_eq!(order(&prior, &recs, 30, 200), vec![RAW_GZIP, PNG]);
        // 失败超过重试期：A 重新进入正常顺序，但已知成功的 B 仍在前
        assert_eq!(order(&prior, &recs, 29, 100 + FAILED_RETRY_SECS), vec![PNG, RAW_GZIP]);
        // 版本未知：沿用记录
        assert_eq!(order(&prior, &recs, 0, 200), vec![PNG, RAW_GZIP]);
    }

    #[test]
    fn most_recent_success_first() {
        let prior = [RAW_GZIP, PNG];
        let recs = [rec(RAW_GZIP, true, 29, 100), rec(PNG, true, 29, 300)];
        assert_eq!(order(&prior, &recs, 29, 400), vec![PNG, RAW_GZIP]);
    }
}
