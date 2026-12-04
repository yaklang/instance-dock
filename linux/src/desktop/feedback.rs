//! Visible feedback for desktop-control operations.
//!
//! Windows paints a terracotta edge glow, a step banner and a virtual cursor
//! over the desktop. Linux compositors do not expose one portable overlay
//! surface (GNOME Wayland blocks global placement), so the console mirrors the
//! same information in its own window and keeps the screenshot annotations for
//! the target border and cursor.

use std::time::{Duration, Instant};

/// Windows/macOS feedback palette. Keep these values in sync with
/// `windows/src/Native/WindowsOperationFeedback.cs`.
pub const TERRACOTTA: u32 = 0xc96b50;
pub const RUNNING: u32 = 0xf7ba8e;
pub const COMPLETED: u32 = 0x98dcb8;
pub const FAILED: u32 = 0xff9e90;

const COMPLETED_VISIBLE: Duration = Duration::from_secs(8);
const FAILED_VISIBLE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackPhase {
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Active,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackStep {
    pub label: String,
    pub state: StepState,
}

#[derive(Debug, Clone)]
pub struct DesktopFeedback {
    pub id: u64,
    pub tool: String,
    pub title: String,
    pub description: String,
    pub context: String,
    pub phase: FeedbackPhase,
    pub steps: Vec<FeedbackStep>,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub error: Option<String>,
}

impl DesktopFeedback {
    pub fn begin<I, S>(
        id: u64,
        tool: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
        context: impl Into<String>,
        steps: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut steps: Vec<FeedbackStep> = steps
            .into_iter()
            .map(|label| FeedbackStep {
                label: label.into(),
                state: StepState::Pending,
            })
            .collect();
        if let Some(first) = steps.first_mut() {
            first.state = StepState::Active;
        }
        Self {
            id,
            tool: tool.into(),
            title: title.into(),
            description: description.into(),
            context: context.into(),
            phase: FeedbackPhase::Running,
            steps,
            started: Instant::now(),
            finished: None,
            error: None,
        }
    }

    /// Finish the current step and make `index` active. Out-of-range indexes
    /// are ignored so a backend cannot panic the MCP thread.
    pub fn advance(&mut self, index: usize) {
        if self.phase != FeedbackPhase::Running || index >= self.steps.len() {
            return;
        }
        for step in &mut self.steps {
            if step.state == StepState::Active {
                step.state = StepState::Done;
            }
        }
        self.steps[index].state = StepState::Active;
    }

    pub fn finish(&mut self) {
        if self.phase == FeedbackPhase::Failed {
            return;
        }
        for step in &mut self.steps {
            if step.state != StepState::Failed {
                step.state = StepState::Done;
            }
        }
        self.phase = FeedbackPhase::Completed;
        self.finished = Some(Instant::now());
    }

    pub fn fail(&mut self, error: impl Into<String>) {
        for step in &mut self.steps {
            if step.state == StepState::Active || step.state == StepState::Pending {
                step.state = StepState::Failed;
                break;
            }
        }
        self.phase = FeedbackPhase::Failed;
        self.error = Some(error.into());
        self.finished = Some(Instant::now());
    }

    pub fn visible(&self) -> bool {
        match self.finished {
            None => true,
            Some(finished) => {
                let hold = if self.phase == FeedbackPhase::Failed {
                    FAILED_VISIBLE
                } else {
                    COMPLETED_VISIBLE
                };
                finished.elapsed() < hold
            }
        }
    }

    pub fn phase_color(&self) -> u32 {
        match self.phase {
            FeedbackPhase::Running => RUNNING,
            FeedbackPhase::Completed => COMPLETED,
            FeedbackPhase::Failed => FAILED,
        }
    }

    pub fn phase_label(&self) -> &'static str {
        match self.phase {
            FeedbackPhase::Running => "执行中",
            FeedbackPhase::Completed => "已完成",
            FeedbackPhase::Failed => "失败",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_advance_and_finish() {
        let mut feedback = DesktopFeedback::begin(
            1,
            "desktop_click",
            "点击界面",
            "点击坐标 (10, 20)",
            "电脑桌面",
            ["定位", "点击", "读回"],
        );
        assert_eq!(feedback.steps[0].state, StepState::Active);
        feedback.advance(1);
        assert_eq!(feedback.steps[0].state, StepState::Done);
        assert_eq!(feedback.steps[1].state, StepState::Active);
        feedback.finish();
        assert_eq!(feedback.phase, FeedbackPhase::Completed);
        assert!(feedback
            .steps
            .iter()
            .all(|step| step.state == StepState::Done));
        assert!(feedback.visible());
    }

    #[test]
    fn failure_marks_the_active_step_and_keeps_it_visible() {
        let mut feedback =
            DesktopFeedback::begin(2, "desktop_scroll", "滚动页面", "", "电脑桌面", ["滚动"]);
        feedback.fail("没有可用的输入后端");
        assert_eq!(feedback.phase, FeedbackPhase::Failed);
        assert_eq!(feedback.steps[0].state, StepState::Failed);
        assert_eq!(feedback.phase_label(), "失败");
        assert!(feedback.visible());
    }

    #[test]
    fn unknown_step_does_not_panic() {
        let mut feedback = DesktopFeedback::begin(3, "desktop_click", "点击", "", "", ["定位"]);
        feedback.advance(99);
        assert_eq!(feedback.steps[0].state, StepState::Active);
    }
}
