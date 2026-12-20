//! 命令信封与越界拒绝（UI-004，ADR-0021）。
//!
//! UI **永远**不能直接改 `World`：它只能提交 `CommandEnvelope`，由引擎线程在
//! 「上一批 Tick 已提交、下一批 Tick 尚未开始」的提交点执行。信封必须带：
//! - `seq`：单调递增序号，重放/乱序直接拒绝；
//! - `target_tick`：命令打算生效的最小 Tick，早于当前 Tick 的“过期命令”拒绝；
//! - `branch_id`：分支标识，跨分支命令拒绝（Stage 2 只有 `main` 分支，
//!   分支创建属后续阶段，但协议先固定下来）。
//!
//! 校验是纯函数，不依赖时间与线程，因而完全可测（`CommandEnvelope::validate`）。

use serde::{Deserialize, Serialize};

/// 目标倍率档位（PRD §3.3：1x/5x/10x/50x/100x）。
pub const SPEED_STEPS: [f64; 5] = [1.0, 5.0, 10.0, 50.0, 100.0];

/// 命令名最大长度（字符），与 `identity.max_name_len` 的硬上限一致。
pub const MAX_NAME_CHARS: usize = 128;

/// 引擎命令。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineCommand {
    Pause,
    Resume,
    /// 精确推进 1 Tick（忽略暂停语义由引擎实现）。
    StepOnce,
    SetSpeed { multiplier: f64 },
    Rename { id: String, name: String },
    SetWatch { id: String, on: bool },
    SetFavorite { id: String, on: bool },
    /// 只读附身（Stage 4）：`id=None` 表示解除。不改变个体决策。
    SetPossession { id: Option<String> },
    SaveSnapshot { path: String },
    LoadSnapshot { path: String },
}

impl EngineCommand {
    pub fn kind(&self) -> &'static str {
        match self {
            EngineCommand::Pause => "pause",
            EngineCommand::Resume => "resume",
            EngineCommand::StepOnce => "step_once",
            EngineCommand::SetSpeed { .. } => "set_speed",
            EngineCommand::Rename { .. } => "rename",
            EngineCommand::SetWatch { .. } => "set_watch",
            EngineCommand::SetFavorite { .. } => "set_favorite",
            EngineCommand::SetPossession { .. } => "set_possession",
            EngineCommand::SaveSnapshot { .. } => "save_snapshot",
            EngineCommand::LoadSnapshot { .. } => "load_snapshot",
        }
    }
}

/// 命令信封。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandEnvelope {
    pub seq: u64,
    pub branch_id: String,
    /// `None` 表示“尽快”（提交点即可执行）。
    pub target_tick: Option<u64>,
    pub command: EngineCommand,
}

/// 拒绝原因。`code` 是稳定字符串，测试与 UI 都按它断言，不看文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandReject {
    /// 分支不匹配。
    BranchMismatch { expected: String, actual: String },
    /// 目标 Tick 已过期（命令会改动历史，不允许）。
    StaleTargetTick { target: u64, current: u64 },
    /// 序号回退或重放。
    SeqOutOfOrder { seq: u64, last: u64 },
    /// 载荷非法（倍率不在档位、名称过长、ID 非法、路径非法……）。
    InvalidPayload { reason: String },
    /// 队列已满。
    QueueFull { capacity: usize },
    /// 该能力未实现（如跨分支载入）。
    NotImplemented { what: String },
    /// 目标不存在。
    UnknownTarget { id: String },
}

impl CommandReject {
    pub fn code(&self) -> &'static str {
        match self {
            CommandReject::BranchMismatch { .. } => "branch_mismatch",
            CommandReject::StaleTargetTick { .. } => "stale_target_tick",
            CommandReject::SeqOutOfOrder { .. } => "seq_out_of_order",
            CommandReject::InvalidPayload { .. } => "invalid_payload",
            CommandReject::QueueFull { .. } => "queue_full",
            CommandReject::NotImplemented { .. } => "not_implemented",
            CommandReject::UnknownTarget { .. } => "unknown_target",
        }
    }

    pub fn message(&self) -> String {
        match self {
            CommandReject::BranchMismatch { expected, actual } => {
                format!("分支不匹配：期望 `{expected}`，收到 `{actual}`")
            }
            CommandReject::StaleTargetTick { target, current } => {
                format!("目标 Tick 已过期：target={target} < current={current}；拒绝改动历史")
            }
            CommandReject::SeqOutOfOrder { seq, last } => {
                format!("命令序号必须单调递增：seq={seq} <= last={last}")
            }
            CommandReject::InvalidPayload { reason } => format!("命令载荷非法：{reason}"),
            CommandReject::QueueFull { capacity } => {
                format!("命令队列已满（容量 {capacity}），请稍后重试")
            }
            CommandReject::NotImplemented { what } => format!("未实现：{what}"),
            CommandReject::UnknownTarget { id } => format!("目标不存在：{id}"),
        }
    }
}

/// 校验上下文（由引擎线程在提交点提供，均为只读快照）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationContext {
    pub current_tick: u64,
    pub branch_id: String,
    /// 最近一次已接受的序号；`0` 表示尚未接受任何命令。
    pub last_seq: u64,
}

/// 命令执行结果（命令被接受与否都返回，UI 必须展示拒绝码）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandResult {
    pub seq: u64,
    pub kind: String,
    pub accepted: bool,
    /// `accepted=true` 时为 `ok`。
    pub code: String,
    pub message: String,
    /// 实际执行时的世界 Tick。
    pub applied_at_tick: u64,
}

impl CommandResult {
    pub fn ok(seq: u64, kind: &str, applied_at_tick: u64) -> Self {
        Self {
            seq,
            kind: kind.to_string(),
            accepted: true,
            code: "ok".to_string(),
            message: String::new(),
            applied_at_tick,
        }
    }

    pub fn rejected(seq: u64, kind: &str, reject: &CommandReject, applied_at_tick: u64) -> Self {
        Self {
            seq,
            kind: kind.to_string(),
            accepted: false,
            code: reject.code().to_string(),
            message: reject.message(),
            applied_at_tick,
        }
    }
}

impl CommandEnvelope {
    /// 纯校验：不触碰世界，不读时钟。
    pub fn validate(&self, ctx: &ValidationContext) -> Result<(), CommandReject> {
        if self.branch_id != ctx.branch_id {
            return Err(CommandReject::BranchMismatch {
                expected: ctx.branch_id.clone(),
                actual: self.branch_id.clone(),
            });
        }
        if self.seq <= ctx.last_seq {
            return Err(CommandReject::SeqOutOfOrder {
                seq: self.seq,
                last: ctx.last_seq,
            });
        }
        if let Some(target) = self.target_tick {
            if target < ctx.current_tick {
                return Err(CommandReject::StaleTargetTick {
                    target,
                    current: ctx.current_tick,
                });
            }
        }
        match &self.command {
            EngineCommand::SetSpeed { multiplier } => {
                if !SPEED_STEPS
                    .iter()
                    .any(|step| (*step - multiplier).abs() < 1e-9)
                {
                    return Err(CommandReject::InvalidPayload {
                        reason: format!(
                            "倍率必须是 {:?} 之一，收到 {multiplier}",
                            SPEED_STEPS
                        ),
                    });
                }
            }
            EngineCommand::Rename { id, name } => {
                crate::types::parse_id(id).map_err(|e| CommandReject::InvalidPayload {
                    reason: e,
                })?;
                if name.trim().is_empty() {
                    return Err(CommandReject::InvalidPayload {
                        reason: "名称不能为空".to_string(),
                    });
                }
                if name.chars().count() > MAX_NAME_CHARS {
                    return Err(CommandReject::InvalidPayload {
                        reason: format!("名称超过 {MAX_NAME_CHARS} 字符"),
                    });
                }
                if name.chars().any(|c| c.is_control()) {
                    return Err(CommandReject::InvalidPayload {
                        reason: "名称包含控制字符".to_string(),
                    });
                }
            }
            EngineCommand::SetWatch { id, .. } | EngineCommand::SetFavorite { id, .. } => {
                crate::types::parse_id(id).map_err(|e| CommandReject::InvalidPayload {
                    reason: e,
                })?;
            }
            EngineCommand::SetPossession { id } => {
                if let Some(id) = id {
                    crate::types::parse_id(id).map_err(|e| CommandReject::InvalidPayload {
                        reason: e,
                    })?;
                }
            }
            EngineCommand::SaveSnapshot { path } | EngineCommand::LoadSnapshot { path } => {
                if path.trim().is_empty() || path.contains('\0') {
                    return Err(CommandReject::InvalidPayload {
                        reason: "快照路径不能为空且不能含 NUL".to_string(),
                    });
                }
            }
            EngineCommand::Pause | EngineCommand::Resume | EngineCommand::StepOnce => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> ValidationContext {
        ValidationContext {
            current_tick: 100,
            branch_id: "main".to_string(),
            last_seq: 5,
        }
    }

    fn env(seq: u64, command: EngineCommand) -> CommandEnvelope {
        CommandEnvelope {
            seq,
            branch_id: "main".to_string(),
            target_tick: None,
            command,
        }
    }

    #[test]
    fn accepts_valid_command() {
        let e = env(6, EngineCommand::Pause);
        assert!(e.validate(&ctx()).is_ok());
    }

    #[test]
    fn rejects_wrong_branch() {
        let mut e = env(6, EngineCommand::Pause);
        e.branch_id = "branch-b".to_string();
        assert_eq!(
            e.validate(&ctx()).unwrap_err().code(),
            "branch_mismatch"
        );
    }

    #[test]
    fn rejects_stale_target_tick() {
        let mut e = env(6, EngineCommand::Pause);
        e.target_tick = Some(99);
        assert_eq!(e.validate(&ctx()).unwrap_err().code(), "stale_target_tick");
        // 末来 Tick 合法。
        e.target_tick = Some(100);
        assert!(e.validate(&ctx()).is_ok());
    }

    #[test]
    fn rejects_replayed_sequence() {
        let e = env(5, EngineCommand::Pause);
        assert_eq!(e.validate(&ctx()).unwrap_err().code(), "seq_out_of_order");
    }

    #[test]
    fn rejects_bad_speed_step() {
        let e = env(6, EngineCommand::SetSpeed { multiplier: 3.0 });
        assert_eq!(e.validate(&ctx()).unwrap_err().code(), "invalid_payload");
        let ok = env(7, EngineCommand::SetSpeed { multiplier: 100.0 });
        assert!(ok.validate(&ctx()).is_ok());
    }

    #[test]
    fn rejects_bad_name_and_id() {
        let long = "长".repeat(MAX_NAME_CHARS + 1);
        assert_eq!(
            env(6, EngineCommand::Rename { id: "1".into(), name: long })
                .validate(&ctx())
                .unwrap_err()
                .code(),
            "invalid_payload"
        );
        assert_eq!(
            env(7, EngineCommand::Rename { id: "not-a-number".into(), name: "ok".into() })
                .validate(&ctx())
                .unwrap_err()
                .code(),
            "invalid_payload"
        );
        assert_eq!(
            env(8, EngineCommand::SetWatch { id: "1".into(), on: true })
                .validate(&ctx())
                .is_ok(),
            true
        );
    }

    #[test]
    fn serde_roundtrip_is_tagged() {
        let e = env(9, EngineCommand::SetSpeed { multiplier: 10.0 });
        let text = serde_json::to_string(&e).unwrap();
        assert!(text.contains("\"type\":\"set_speed\""));
        let back: CommandEnvelope = serde_json::from_str(&text).unwrap();
        assert_eq!(back, e);
    }
}
