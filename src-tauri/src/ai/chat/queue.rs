//! Messages you send while the agent works wait in a queue held here and
//! mirrored to the webview by `queue` events (spec 0029 AC-26). Each turn
//! end sends the next one, unless Stop paused the queue; then each item
//! waits for its Send now. A fresh message you send while idle resumes it.

use super::app_state::Picture;
use super::message::{self, Outgoing};
use super::{lock, now_ms, ChatSession};
use crate::ai::events::{AiEvent, QueuedView};
use crate::ai::tools::TaskLimits;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// How many sent messages Retry can find again.
const SENT_KEPT: usize = 50;

pub(super) struct Queued {
    id: String,
    out: Outgoing,
    picture: Picture,
    limits: TaskLimits,
}

#[derive(Default)]
pub(super) struct Queue {
    items: VecDeque<Queued>,
    paused: bool,
    /// Messages already sent, oldest first, for Retry.
    sent: VecDeque<(String, Outgoing)>,
}

impl ChatSession {
    fn emit_queue(&self, q: &Queue) {
        self.emit(AiEvent::Queue {
            items: q
                .items
                .iter()
                .map(|i| QueuedView {
                    id: i.id.clone(),
                    text: i.out.text.clone(),
                    label: i.out.mode.label().map(str::to_string),
                })
                .collect(),
            paused: q.paused,
        });
    }

    /// Sends `out` now, or queues it while a turn runs. Returns the
    /// message id and whether it was queued.
    pub fn submit(
        self: &Arc<Self>,
        out: Outgoing,
        picture: Picture,
        limits: TaskLimits,
    ) -> Result<(String, bool), String> {
        if self.is_ended() {
            return Err("session_ended".into());
        }
        if lock(&self.driver).is_none() {
            return Err("not_ready".into());
        }
        out.check(&picture)?;
        let item = Queued {
            id: uuid::Uuid::new_v4().to_string(),
            out,
            picture,
            limits,
        };
        let id = item.id.clone();
        let mut q = lock(&self.queue);
        if self.busy.load(Ordering::SeqCst) {
            q.items.push_back(item);
            self.emit_queue(&q);
            return Ok((id, true));
        }
        if q.paused {
            q.paused = false;
            self.emit_queue(&q);
        }
        drop(q);
        self.dispatch(item);
        Ok((id, false))
    }

    /// Retry on a reply: sends the message before it again.
    pub fn retry(self: &Arc<Self>, message_id: &str) -> Result<(String, bool), String> {
        let out = lock(&self.queue)
            .sent
            .iter()
            .find(|(id, _)| id == message_id)
            .map(|(_, o)| o.clone())
            .ok_or("not_found")?;
        self.submit(out, self.picture(), self.limits())
    }

    /// Edit, Remove or Send now on a queued item.
    pub fn queue_update(
        self: &Arc<Self>,
        message_id: &str,
        text: Option<String>,
        remove: bool,
        send_now: bool,
    ) -> Result<(), String> {
        if self.is_ended() {
            return Err("session_ended".into());
        }
        let mut q = lock(&self.queue);
        let at = q
            .items
            .iter()
            .position(|i| i.id == message_id)
            .ok_or("not_found")?;
        if remove {
            q.items.remove(at);
            self.emit_queue(&q);
            return Ok(());
        }
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            q.items[at].out.text = text;
        }
        if send_now {
            q.paused = false;
            let item = q.items.remove(at).ok_or("not_found")?;
            if self.busy.load(Ordering::SeqCst) {
                q.items.push_front(item);
            } else {
                self.emit_queue(&q);
                drop(q);
                self.dispatch(item);
                return Ok(());
            }
        }
        self.emit_queue(&q);
        Ok(())
    }

    /// Stop pauses the queue (AC-26).
    pub(super) fn pause_queue(&self) {
        let mut q = lock(&self.queue);
        if !q.paused {
            q.paused = true;
            self.emit_queue(&q);
        }
    }

    /// A turn ended: the next queued message goes, unless paused.
    pub(super) fn next(self: &Arc<Self>) {
        let mut q = lock(&self.queue);
        if q.paused || self.busy.load(Ordering::SeqCst) {
            return;
        }
        let Some(item) = q.items.pop_front() else {
            return;
        };
        self.emit_queue(&q);
        drop(q);
        self.dispatch(item);
    }

    /// Starts the turn for `item`: your message shows, then the agent gets
    /// the app state, the chips' blocks and the mode's template.
    fn dispatch(self: &Arc<Self>, item: Queued) {
        let Some(driver) = lock(&self.driver).clone() else {
            return;
        };
        if self.busy.swap(true, Ordering::SeqCst) {
            let mut q = lock(&self.queue);
            q.items.push_front(item);
            self.emit_queue(&q);
            return;
        }
        {
            let mut q = lock(&self.queue);
            q.sent.push_back((item.id.clone(), item.out.clone()));
            if q.sent.len() > SENT_KEPT {
                q.sent.pop_front();
            }
        }
        self.emit(AiEvent::UserMessage {
            id: item.id.clone(),
            text: item.out.text.trim().to_string(),
            label: item.out.mode.label().map(str::to_string),
            detail: item.out.detail(),
            chips: item.out.chips.iter().map(|c| c.name.clone()).collect(),
            at: now_ms(),
        });
        self.set_picture(item.picture.clone());
        self.max_tool_calls
            .store(item.limits.max_tool_calls, Ordering::SeqCst);
        self.read_timeout_secs
            .store(item.limits.read_timeout_secs, Ordering::SeqCst);
        self.tool_calls.store(0, Ordering::SeqCst);
        self.stopping.store(false, Ordering::SeqCst);
        lock(&self.stream).unparsed_shown = false;
        let session = self.clone();
        tauri::async_runtime::spawn(async move {
            let text = message::compose(&session, &item.out, &item.picture).await;
            if session.is_ended() {
                return;
            }
            if let Err(e) = driver.send(&text) {
                log::info!("ai chat {}: send failed: {e}", session.id);
                session.busy.store(false, Ordering::SeqCst);
                session.emit(AiEvent::Notice {
                    text: "The message could not reach the agent.".into(),
                });
                session.emit(AiEvent::TurnEnd { usage: None });
            }
        });
    }
}
