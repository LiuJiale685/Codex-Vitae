//! DTO 公共类型。

use cv_core::OrganismId;
use serde::{Deserialize, Serialize};

/// `organism_id` 的 JSON 表示：十进制原始值的字符串。
///
/// 不能用 JSON number：`organism_id` 是 64 位，超出 JS `Number` 的精确整数范围
/// （2^53），传到前端会静默丢精度，进而把命令打到错误个体上。
pub fn id_text(id: OrganismId) -> String {
    id.raw().to_string()
}

/// 解析 UI 传来的 ID 字符串。
pub fn parse_id(text: &str) -> Result<OrganismId, String> {
    text.trim()
        .parse::<u64>()
        .map(OrganismId::from_raw)
        .map_err(|e| format!("非法 organism_id `{text}`: {e}"))
}

/// 个体引用 + 展示名（族谱/亲代/子代列表用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdName {
    pub id: String,
    pub name: String,
    pub alive: bool,
    pub trophic_mode: String,
    pub birth_tick: u64,
    pub death_tick: Option<u64>,
}
