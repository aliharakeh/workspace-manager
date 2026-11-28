//! `Notices`: where toasts come from. Stores and panels have no window, so
//! they push a [`Notice`] here and the shell (which has the window) shows it.
//! The last notices are kept so tests can assert on them.

use gpui::{Context, EventEmitter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub level: Level,
    pub message: String,
}

const KEEP: usize = 50;

#[derive(Default)]
pub struct Notices {
    /// The most recent notices, oldest first.
    pub log: Vec<Notice>,
}

impl EventEmitter<Notice> for Notices {}

impl Notices {
    pub fn push(&mut self, level: Level, message: impl Into<String>, cx: &mut Context<Self>) {
        let notice = Notice {
            level,
            message: message.into(),
        };
        self.log.push(notice.clone());
        if self.log.len() > KEEP {
            self.log.remove(0);
        }
        cx.emit(notice);
    }

    /// `toast.error(...)`.
    pub fn error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.push(Level::Error, message, cx);
    }

    /// `toast.success(...)`.
    pub fn success(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.push(Level::Success, message, cx);
    }

    /// `toast.warning(...)`.
    pub fn warning(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.push(Level::Warning, message, cx);
    }

    /// `toast(...)`.
    pub fn info(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.push(Level::Info, message, cx);
    }

    /// The errors shown so far (for tests).
    pub fn errors(&self) -> Vec<&str> {
        self.log
            .iter()
            .filter(|n| n.level == Level::Error)
            .map(|n| n.message.as_str())
            .collect()
    }
}
