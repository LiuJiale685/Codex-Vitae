//! PresentationBridge：UI 数据通道的**只读**出口。
//!
//! 约束（技术架构 §2.2 / §8，ADR-0021）：
//! - 输入永远是 `&World`，本 crate 不提供任何 `&mut World` 入口；
//!   UI 的写操作只能变成命令，由引擎线程在自己的提交点执行。
//! - 所有输出只由 `(World, Tick)` 决定；不使用墙钟、不读取环境变量，
//!   因此同一世界重复取帧得到逐字节相同的结果（`frame_is_deterministic` 测试）。
//! - 大数组走二进制（个体精灵与图层网格），小对象走 JSON（面板/档案/族谱）。
//! - 世界年龄只显示模拟日；模拟年未校准（CAL-002），显示 `not_calibrated`，
//!   不编造纪元时长。

pub mod command;
pub mod contour;
pub mod events;
pub mod frame;
pub mod individual;
pub mod layers;
pub mod pedigree;
pub mod possession;
pub mod social;
pub mod stage;
pub mod stats;
pub mod status;
pub mod types;

pub use command::{
    CommandEnvelope, CommandReject, CommandResult, EngineCommand, SPEED_STEPS,
};
pub use contour::{derive_contours, ContourGrid, ContourParams, ContourSegment};
pub use events::{event_markers, EventDto, EventFilter, EventMarker, EventPage, FactDto, HypothesisDto};
pub use frame::{
    decode_organisms, encode_organisms, FrameHeader, OrganismSprite, FRAME_FORMAT_VERSION,
    FRAME_MAGIC,
};
pub use individual::{BehaviorEvidenceDto, GenomeSummary, IndividualDetail, NameEntryDto, PhenotypeSummary};
pub use possession::{
    possession_view, DecisionEvidenceDto, DecisionInputsDto, FailureClassDto, ObservationMetaDto,
    PossessionSubjectDto, PossessionView, ScoreBreakdownDto, TargetResolutionDto,
};
pub use layers::{
    decode_layer, encode_layer, LayerGrid, LayerId, LayerPayload, LayerStatus, UI_LAYER_COUNT,
};
pub use pedigree::{PedigreeNode, PedigreeSection, PedigreeView};
pub use social::{
    social_view, social_window, BondDto, CareDto, MembershipDto, ReproductionEventDto,
    SocialTraitDto, SocialView, SocialWindowDto,
};
pub use stage::StageInfo;
pub use stats::{EcologyStats, ResourceTotals, RuntimeMetrics, TrendPoint};
pub use status::{env_cell, EnvCellInfo, WorldStatus};
pub use types::{id_text, parse_id, IdName};
