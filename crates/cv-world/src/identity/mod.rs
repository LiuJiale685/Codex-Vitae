//! 个体展示名、名称历史、关注与收藏（PED-P1-01/02，PRD §5.7.5）。
//!
//! 设计边界（ADR-0023）：
//! - **自动名由 `organism_id` 确定性派生**，不占 RNG、不写随机流、不需要持久化：
//!   同一 ID 在任何时候、任何分支、任何快照恢复后都得到同一个自动名。
//! - **允许重名**：名称不是主键，重名不触发任何合并或冲突处理。
//! - **只有玩家改名才落历史**：自动名不落盘（可派生），避免快照随个体数膨胀。
//! - 关注（watch）与收藏（favorite）是两个独立集合，可分别增删，随快照持久化。
//! - 本模块**不持有**活体列表；死亡个体同样可以改名、关注、收藏与查看历史。

use std::collections::{BTreeMap, BTreeSet};

use cv_core::hash::StableHasher;
use cv_core::OrganismId;
use serde::{Deserialize, Serialize};

/// 代码内词表标识。基线 `identity.vocabulary_id` 必须复述此值。
pub const DEFAULT_VOCABULARY_ID: &str = "cv-default-v1";

/// 身份扩展 schema 版本（快照 `identity` 段）。
pub const IDENTITY_SCHEMA_VERSION: u32 = 1;

/// 命名词表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vocabulary {
    pub id: &'static str,
    pub first: &'static [&'static str],
    pub second: &'static [&'static str],
}

const FIRST_WORDS: &[&str] = &[
    "苔原", "针叶", "湿地", "河口", "高原", "沙丘", "溪谷", "林缘", "荒坡", "盐沼", "红壤",
    "暗礁", "冰蚀", "雾林", "石滩", "草甸", "河漫", "滨海", "丘间", "深潭", "霜原", "暖坡",
    "浅滩", "风蚀",
];

const SECOND_WORDS: &[&str] = &[
    "白桦", "水杉", "灰藻", "青苔", "岩蕨", "苔草", "旱柳", "浮萍", "红藻", "地衣", "灯芯",
    "芦苇", "香蒲", "冷杉", "榆荚", "石松", "菌丝", "硅藻", "海蓬", "铁线", "碱茅", "沙棘",
    "水韭", "雪莲",
];

const VOCABULARY: Vocabulary = Vocabulary {
    id: DEFAULT_VOCABULARY_ID,
    first: FIRST_WORDS,
    second: SECOND_WORDS,
};

/// 默认词表。
pub fn default_vocabulary() -> &'static Vocabulary {
    &VOCABULARY
}

/// 命名规则。词表由 `vocabulary_id` 绑定到代码常量。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamingRule {
    pub vocabulary_id: String,
    /// 序号位数（不足补零）。
    pub digits: u32,
    /// 词与序号之间的分隔符。
    pub number_separator: String,
    /// 改名允许的最大字符数。
    pub max_name_len: usize,
}

impl Default for NamingRule {
    fn default() -> Self {
        Self {
            vocabulary_id: DEFAULT_VOCABULARY_ID.to_string(),
            digits: 4,
            number_separator: " ".to_string(),
            max_name_len: 32,
        }
    }
}

impl NamingRule {
    pub fn validate(&self) -> Result<(), String> {
        if self.vocabulary_id != DEFAULT_VOCABULARY_ID {
            return Err(format!(
                "未知命名词表 `{}`，代码内只有 `{DEFAULT_VOCABULARY_ID}`",
                self.vocabulary_id
            ));
        }
        if self.digits == 0 || self.digits > 8 {
            return Err(format!("命名序号位数必须在 1..=8，当前 {}", self.digits));
        }
        if self.max_name_len < 2 || self.max_name_len > 128 {
            return Err(format!("max_name_len 必须在 2..=128，当前 {}", self.max_name_len));
        }
        Ok(())
    }
}

/// 自动名：`{词一}·{词二}{分隔符}{序号}`。
///
/// 纯函数：输入相同 ID 与规则，任何时刻输出一致。
pub fn auto_name(id: OrganismId, rule: &NamingRule) -> String {
    let v = default_vocabulary();
    let mut hasher = StableHasher::new().domain("cv.identity.name");
    hasher.write_u64(id.raw());
    let h = hasher.finish();
    let first = v.first[(h % v.first.len() as u64) as usize];
    let second = v.second[((h >> 16) % v.second.len() as u64) as usize];
    let modulus = 10u64.pow(rule.digits);
    let number = (h >> 32) % modulus;
    format!(
        "{first}·{second}{}{:0width$}",
        rule.number_separator,
        number,
        width = rule.digits as usize
    )
}

/// 名称来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameSource {
    /// 自动派生名（改名后才落历史）。
    Auto,
    /// 玩家改名。
    Player,
}

impl NameSource {
    pub fn as_str(self) -> &'static str {
        match self {
            NameSource::Auto => "auto",
            NameSource::Player => "player",
        }
    }
}

/// 一段名称有效期。`to_tick = None` 表示当前仍有效。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameEntry {
    pub name: String,
    pub from_tick: u64,
    pub to_tick: Option<u64>,
    pub source: NameSource,
}

impl NameEntry {
    pub fn is_current(&self, tick: u64) -> bool {
        self.from_tick <= tick && self.to_tick.map(|to| tick < to).unwrap_or(true)
    }
}

/// 改名失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    EmptyName,
    TooLong { chars: usize, max: usize },
    ControlCharacter { ch: char },
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IdentityError::EmptyName => write!(f, "名称不能为空"),
            IdentityError::TooLong { chars, max } => {
                write!(f, "名称过长：{chars} 字符，上限 {max}")
            }
            IdentityError::ControlCharacter { ch } => {
                write!(f, "名称不能包含控制字符 U+{:04X}", *ch as u32)
            }
        }
    }
}

impl std::error::Error for IdentityError {}

/// 身份扩展注册表。随快照 `identity` 段持久化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdentityRegistry {
    pub rule: NamingRule,
    /// 只保存玩家改名产生的历史；自动名可派生，不落盘。
    #[serde(default)]
    names: BTreeMap<OrganismId, Vec<NameEntry>>,
    #[serde(default)]
    watched: BTreeSet<OrganismId>,
    #[serde(default)]
    favorites: BTreeSet<OrganismId>,
}

impl Default for IdentityRegistry {
    fn default() -> Self {
        Self::new(NamingRule::default())
    }
}

impl IdentityRegistry {
    pub fn new(rule: NamingRule) -> Self {
        Self {
            rule,
            names: BTreeMap::new(),
            watched: BTreeSet::new(),
            favorites: BTreeSet::new(),
        }
    }

    pub fn rule(&self) -> &NamingRule {
        &self.rule
    }

    /// 当前展示名：有有效玩家名用玩家名，否则用派生自动名。
    pub fn display_name(&self, id: OrganismId) -> String {
        match self.current_entry(id) {
            Some(entry) => entry.name.clone(),
            None => auto_name(id, &self.rule),
        }
    }

    fn current_entry(&self, id: OrganismId) -> Option<&NameEntry> {
        self.names
            .get(&id)
            .and_then(|entries| entries.iter().rev().find(|e| e.to_tick.is_none()))
    }

    /// 名称历史（含自动名起点）。`birth_tick` 用于给自动名段定起点。
    pub fn name_history(&self, id: OrganismId, birth_tick: u64) -> Vec<NameEntry> {
        match self.names.get(&id) {
            Some(entries) if !entries.is_empty() => entries.clone(),
            _ => vec![NameEntry {
                name: auto_name(id, &self.rule),
                from_tick: birth_tick,
                to_tick: None,
                source: NameSource::Auto,
            }],
        }
    }

    /// 玩家改名。保留完整历史；`organism_id` 不变。
    ///
    /// 与当前展示名相同时视为无操作（不写空历史段）。
    pub fn rename(
        &mut self,
        id: OrganismId,
        new_name: &str,
        tick: u64,
        birth_tick: u64,
    ) -> Result<String, IdentityError> {
        let trimmed = new_name.trim();
        validate_name(trimmed, self.rule.max_name_len)?;
        if trimmed == self.display_name(id) {
            return Ok(trimmed.to_string());
        }
        let entries = self.names.entry(id).or_insert_with(|| {
            vec![NameEntry {
                name: auto_name(id, &self.rule),
                from_tick: birth_tick,
                to_tick: None,
                source: NameSource::Auto,
            }]
        });
        if let Some(last) = entries.last_mut() {
            last.to_tick = Some(tick);
        }
        entries.push(NameEntry {
            name: trimmed.to_string(),
            from_tick: tick,
            to_tick: None,
            source: NameSource::Player,
        });
        Ok(trimmed.to_string())
    }

    /// 关注：持续跟踪标记。返回操作后的状态。
    pub fn set_watched(&mut self, id: OrganismId, on: bool) -> bool {
        if on {
            self.watched.insert(id);
        } else {
            self.watched.remove(&id);
        }
        on
    }

    /// 收藏：档案入口标记，与关注相互独立。
    pub fn set_favorite(&mut self, id: OrganismId, on: bool) -> bool {
        if on {
            self.favorites.insert(id);
        } else {
            self.favorites.remove(&id);
        }
        on
    }

    pub fn is_watched(&self, id: OrganismId) -> bool {
        self.watched.contains(&id)
    }

    pub fn is_favorite(&self, id: OrganismId) -> bool {
        self.favorites.contains(&id)
    }

    pub fn watched(&self) -> impl Iterator<Item = OrganismId> + '_ {
        self.watched.iter().copied()
    }

    pub fn favorites(&self) -> impl Iterator<Item = OrganismId> + '_ {
        self.favorites.iter().copied()
    }

    pub fn watched_count(&self) -> usize {
        self.watched.len()
    }

    pub fn favorite_count(&self) -> usize {
        self.favorites.len()
    }

    /// 有改名历史的个体数（快照对比与报告用）。
    pub fn renamed_count(&self) -> usize {
        self.names.len()
    }

    /// 身份扩展状态的稳定哈希：用于快照往返与分支一致性核对。
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new().domain("cv.identity.registry");
        h.write_bytes(self.rule.vocabulary_id.as_bytes());
        h.write_u32(self.rule.digits);
        h.write_bytes(self.rule.number_separator.as_bytes());
        h.write_u32(self.rule.max_name_len as u32);
        for (id, entries) in &self.names {
            h.write_u64(id.raw());
            for e in entries {
                h.write_bytes(e.name.as_bytes());
                h.write_u64(e.from_tick);
                h.write_u64(e.to_tick.unwrap_or(u64::MAX));
                h.write_byte(e.source.as_str().as_bytes()[0]);
            }
        }
        for id in &self.watched {
            h.write_u64(id.raw());
            h.write_byte(0xA1);
        }
        for id in &self.favorites {
            h.write_u64(id.raw());
            h.write_byte(0xA2);
        }
        h.finish()
    }
}

fn validate_name(name: &str, max_len: usize) -> Result<(), IdentityError> {
    if name.is_empty() {
        return Err(IdentityError::EmptyName);
    }
    let chars = name.chars().count();
    if chars > max_len {
        return Err(IdentityError::TooLong {
            chars,
            max: max_len,
        });
    }
    if let Some(ch) = name.chars().find(|c| c.is_control()) {
        return Err(IdentityError::ControlCharacter { ch });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seq: u32) -> OrganismId {
        OrganismId::compose(7, 0, seq)
    }

    #[test]
    fn auto_name_is_deterministic_and_derived_from_id() {
        let rule = NamingRule::default();
        let a = auto_name(id(1), &rule);
        let b = auto_name(id(1), &rule);
        assert_eq!(a, b);
        assert!(a.contains('·'));
        assert_eq!(a.chars().rev().take(rule.digits as usize).count(), 4);
        // 不同 ID 通常得到不同名字，但**不保证唯一**（允许重名）。
        let c = auto_name(id(2), &rule);
        assert_ne!(a, c);
    }

    #[test]
    fn rename_keeps_history_and_allows_duplicates() {
        let mut reg = IdentityRegistry::default();
        let a = id(10);
        let b = id(11);
        let auto_a = reg.display_name(a);
        let n1 = reg.rename(a, "老苔原", 100, 10).unwrap();
        let n2 = reg.rename(a, "老苔原二号", 200, 10).unwrap();
        assert_eq!(n1, "老苔原");
        assert_eq!(n2, "老苔原二号");
        assert_eq!(reg.display_name(a), "老苔原二号");

        let history = reg.name_history(a, 10);
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].source, NameSource::Auto);
        assert_eq!(history[0].name, auto_a);
        assert_eq!(history[0].to_tick, Some(100));
        assert_eq!(history[1].name, "老苔原");
        assert_eq!(history[1].to_tick, Some(200));
        assert_eq!(history[2].from_tick, 200);
        assert_eq!(history[2].to_tick, None);

        // 重名允许：另一个个体取完全相同的名字不报错。
        reg.rename(b, "老苔原二号", 300, 20).unwrap();
        assert_eq!(reg.display_name(b), "老苔原二号");
    }

    #[test]
    fn rename_validation_rejects_bad_names() {
        let mut reg = IdentityRegistry::default();
        let a = id(12);
        assert_eq!(reg.rename(a, "   ", 1, 0), Err(IdentityError::EmptyName));
        assert!(matches!(
            reg.rename(a, &"长".repeat(33), 1, 0),
            Err(IdentityError::TooLong { .. })
        ));
        assert!(matches!(
            reg.rename(a, "坏\u{7}名", 1, 0),
            Err(IdentityError::ControlCharacter { .. })
        ));
        // 失败不得写历史。
        assert_eq!(reg.renamed_count(), 0);
    }

    #[test]
    fn watch_and_favorite_are_independent() {
        let mut reg = IdentityRegistry::default();
        let a = id(13);
        reg.set_watched(a, true);
        assert!(reg.is_watched(a));
        assert!(!reg.is_favorite(a));
        reg.set_favorite(a, true);
        reg.set_watched(a, false);
        assert!(!reg.is_watched(a));
        assert!(reg.is_favorite(a));
        reg.set_favorite(a, false);
        assert_eq!(reg.favorite_count(), 0);
    }

    #[test]
    fn history_is_stable_when_auto_name_not_materialised() {
        let reg = IdentityRegistry::default();
        let a = id(14);
        let hist = reg.name_history(a, 42);
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].from_tick, 42);
        assert_eq!(hist[0].to_tick, None);
        assert_eq!(hist[0].source, NameSource::Auto);
        assert_eq!(hist[0].name, reg.display_name(a));
    }
}
