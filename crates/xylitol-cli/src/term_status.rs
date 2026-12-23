//! Herdr Tier 1 被动终端状态信号（~40 行）：向 TTY 输出 OSC 9;4 与标题状态位，
//! 让 `herdr.dev/tui` 与 `herdr.dev/app` 精准感知 `working / blocked / idle / done`。

use std::io::{self, IsTerminal, Write};
use xylitol_sdk::{Fact, ThreadStatus};

/// Herdr 可识别的四态终端信号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HerdrTermState {
    Working,
    Blocked,
    Idle,
    Done,
}

/// 由 `[[Thread]]` 状态与挂起决策状态映射 Herdr 终端信号。
pub fn state_from_thread(status: ThreadStatus, has_pending_decisions: bool) -> HerdrTermState {
    if has_pending_decisions
        || matches!(
            status,
            ThreadStatus::WaitingDecision | ThreadStatus::NeedsRecovery
        )
    {
        return HerdrTermState::Blocked;
    }
    match status {
        ThreadStatus::Running => HerdrTermState::Working,
        ThreadStatus::Idle | ThreadStatus::Archived | ThreadStatus::BudgetExhausted => {
            HerdrTermState::Idle
        }
        ThreadStatus::WaitingDecision | ThreadStatus::NeedsRecovery => HerdrTermState::Blocked,
    }
}

/// 由单条已落盘 `[[Fact]]` 推导瞬时终端信号变更。
pub fn state_from_fact(fact: &Fact) -> Option<HerdrTermState> {
    match fact {
        Fact::TurnStarted { .. } | Fact::DecisionResolved { .. } => Some(HerdrTermState::Working),
        Fact::DecisionRequested { .. } | Fact::ToolCallIndeterminate { .. } => {
            Some(HerdrTermState::Blocked)
        }
        Fact::TurnCompleted { .. } => Some(HerdrTermState::Done),
        Fact::TurnCancelled { .. } | Fact::BudgetExhausted { .. } => Some(HerdrTermState::Idle),
        _ => None,
    }
}

/// 生成规范 OSC 9;4（终端进度/注意态）与标题状态序列。
pub fn format_osc_sequence(state: HerdrTermState) -> &'static str {
    match state {
        HerdrTermState::Working => "\x1b]9;4;3;0\x07\x1b]0;xylitol [working]\x07",
        HerdrTermState::Blocked => "\x1b]9;4;4;100\x07\x1b]0;xylitol [blocked]\x07",
        HerdrTermState::Done => "\x1b]9;4;0;0\x07\x1b]0;xylitol [done]\x07",
        HerdrTermState::Idle => "\x1b]9;4;0;0\x07\x1b]0;xylitol [idle]\x07",
    }
}

/// 向指定输出流写入终端状态信号（受 TTY 与 `XYLITOL_TERM_STATUS=0` 门控）。
pub fn write_term_status<W: Write>(
    writer: &mut W,
    state: HerdrTermState,
    is_tty: bool,
    disabled_by_env: bool,
) -> io::Result<bool> {
    if !is_tty || disabled_by_env {
        return Ok(false);
    }
    writer.write_all(format_osc_sequence(state).as_bytes())?;
    writer.flush()?;
    Ok(true)
}

/// 向当前进程 `stderr` 输出被动终端状态信号（非 TTY 或 `XYLITOL_TERM_STATUS=0` 时零输出）。
pub fn emit_stderr_status(state: HerdrTermState) {
    let disabled = std::env::var("XYLITOL_TERM_STATUS").is_ok_and(|v| v == "0");
    let mut err = io::stderr();
    let is_tty = err.is_terminal();
    let _ = write_term_status(&mut err, state, is_tty, disabled);
}
