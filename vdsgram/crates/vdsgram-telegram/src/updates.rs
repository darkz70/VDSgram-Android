//! Sequential update consumption without cancelling grammers' internal state
//! machine whenever the host times out waiting for the next event.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use grammers_client::client::UpdatesConfiguration;
use grammers_client::update::Update;
use tokio::sync::Notify;

use crate::{Error, Telegram};

const CAPACITY: usize = 256;

/// Live changes, or a signal that the view must be reloaded from Telegram.
/// This is not a durable message log: missed updates and history are recovered
/// by explicitly reloading dialogs and open conversations.
pub enum StreamEvent {
    Update(Update),
    /// One or more updates were dropped. Reload the chat list and open history.
    ResyncRequired,
    /// The stream stopped. Reconnect rather than assuming the view is current.
    Disconnected(String),
}

enum Item<T> {
    Update(T),
    Resync,
    Disconnected(String),
}

struct State<T> {
    queue: VecDeque<Item<T>>,
    closed: bool,
}

pub(crate) struct EventBuffer<T> {
    state: Mutex<State<T>>,
    ready: Notify,
    capacity: usize,
}

impl<T> EventBuffer<T> {
    fn new(capacity: usize) -> Self {
        assert!(capacity >= 2);
        Self { state: Mutex::new(State { queue: VecDeque::new(), closed: false }), ready: Notify::new(), capacity }
    }

    fn push(&self, item: Item<T>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed { return; }
        if state.queue.len() >= self.capacity {
            // Never silently discard updates: a refresh marker precedes the
            // newest event and all prior queued events are discarded together.
            state.queue.clear();
            state.queue.push_back(Item::Resync);
        }
        state.queue.push_back(item);
        drop(state);
        self.ready.notify_one();
    }

    fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        self.ready.notify_one();
    }

    async fn next(&self) -> Option<Item<T>> {
        loop {
            // Register before checking the queue, so that the producer cannot
            // notify between the empty check and waiting.
            let notified = self.ready.notified();
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(item) = state.queue.pop_front() { return Some(item); }
                if state.closed { return None; }
            }
            notified.await;
        }
    }
}

impl Telegram {
    /// Start the single update consumer, after authorization. The UI should
    /// first load dialogs; channel recovery needs cached peer access hashes.
    /// The first event is `ResyncRequired`: the application must reload its
    /// view rather than relying on a cursor without a durable local cache.
    ///
    /// Once started, the task consumes updates continuously while the Tokio
    /// runtime is running. Only one receiver is permitted per Telegram object.
    pub async fn start_updates(&mut self) -> Result<(), Error> {
        if self.updates.is_some() { return Err(Error::State("update stream already started".into())); }
        if !self.is_authorized().await? { return Err(Error::State("sign in before starting updates".into())); }
        let raw = self.raw_updates.take().ok_or_else(|| Error::State("update stream unavailable; reconnect".into()))?;
        let mut stream = self.client.stream_updates(raw, UpdatesConfiguration {
            catch_up: false,
            // Grammers must not drop updates without notifying the host. The
            // bounded application queue below explicitly signals overflow.
            update_queue_limit: None,
        }).await.map_err(|e| Error::Session(format!("cannot start updates: {e}; reconnect")))?;
        let buffer = Arc::new(EventBuffer::new(CAPACITY));
        buffer.push(Item::Resync);
        let sink = buffer.clone();
        let task = tokio::spawn(async move {
            loop {
                match stream.next().await {
                    Ok(update) => sink.push(Item::Update(update)),
                    Err(error) => {
                        sink.push(Item::Disconnected(error.to_string()));
                        break;
                    }
                }
            }
            sink.close();
        });
        self.updates = Some(buffer);
        self.updates_task = Some(task);
        Ok(())
    }

    /// Wait for a change. Cancelling this wait does not cancel update
    /// processing. Returns `None` when the stream has stopped and drained.
    pub async fn next_update(&mut self) -> Result<Option<StreamEvent>, Error> {
        let buffer = self.updates.as_ref().ok_or_else(|| Error::State("update stream has not been started".into()))?;
        Ok(buffer.next().await.map(|item| match item {
            Item::Update(update) => StreamEvent::Update(update),
            Item::Resync => StreamEvent::ResyncRequired,
            Item::Disconnected(error) => StreamEvent::Disconnected(error),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn overflow_requires_resync_before_newest_event() {
        let queue = EventBuffer::new(2);
        queue.push(Item::Update(1));
        queue.push(Item::Update(2));
        queue.push(Item::Update(3));
        assert!(matches!(queue.next().await, Some(Item::Resync)));
        assert!(matches!(queue.next().await, Some(Item::Update(3))));
        queue.close();
        assert!(queue.next().await.is_none());
    }

    #[tokio::test]
    async fn close_delivers_queued_events_before_end() {
        let queue = EventBuffer::new(4);
        queue.push(Item::Update(7));
        queue.push(Item::Disconnected("closed".into()));
        queue.close();
        assert!(matches!(queue.next().await, Some(Item::Update(7))));
        assert!(matches!(queue.next().await, Some(Item::Disconnected(_))));
        assert!(queue.next().await.is_none());
    }
}
