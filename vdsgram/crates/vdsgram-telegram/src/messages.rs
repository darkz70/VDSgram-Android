//! Dialog and message operations. None of the read operations mark messages
//! as read implicitly; marking read is an explicit user action.

use grammers_client::tl;
use grammers_session::Session;

use crate::{Dialog, Error, Message, Peer, PeerId, PeerKind, PeerRef, Telegram};

/// A page in chronological order, with an indication of older messages.
pub struct History {
    pub messages: Vec<Message>,
    pub more: bool,
}

fn limit(value: usize) -> Result<usize, Error> {
    if (1..=100).contains(&value) { Ok(value) }
    else { Err(Error::Configuration("page size must be between 1 and 100".into())) }
}

impl Telegram {
    /// Most recent dialogs first. Grammers automatically caches the access
    /// hashes needed to perform later operations by peer identifier.
    pub async fn dialogs(&self, page_size: usize) -> Result<Vec<Dialog>, Error> {
        let page_size = limit(page_size)?;
        let mut iter = self.client.iter_dialogs().limit(page_size);
        let mut dialogs = Vec::new();
        while let Some(dialog) = iter.next().await.map_err(|e| Error::Network(e.to_string()))? {
            dialogs.push(dialog);
        }
        Ok(dialogs)
    }

    /// Obtain a peer using its cached authorization. Users and channels that
    /// have not been encountered must first be resolved or loaded as dialogs.
    pub async fn peer_ref(&self, peer: PeerId) -> Result<PeerRef, Error> {
        match self.session.peer_ref(peer).await.map_err(|e| Error::Session(e.to_string()))? {
            Some(reference) => Ok(reference),
            None if peer.kind() == PeerKind::Chat => Ok(peer.to_ambient_ref()),
            None => Err(Error::State("peer is not known; load dialogs or resolve its username first".into())),
        }
    }

    /// Resolve a public username, returning `None` when it does not exist.
    /// This is a Telegram request; callers should not invoke it repeatedly.
    pub async fn resolve_username(&self, username: &str) -> Result<Option<Peer>, Error> {
        let username = username.trim().trim_start_matches('@');
        if username.is_empty() { return Err(Error::Configuration("username is empty".into())); }
        self.client.resolve_username(username).await.map_err(|e| Error::Network(e.to_string()))
    }

    /// Load messages older than `offset_id` (exclusive); 0 means the latest.
    /// Does not mark the conversation as read.
    pub async fn history(&self, peer: PeerId, page_size: usize, offset_id: i32) -> Result<History, Error> {
        let page_size = limit(page_size)?;
        if offset_id < 0 { return Err(Error::Configuration("history offset must not be negative".into())); }
        let reference = self.peer_ref(peer).await?;
        let mut iter = self.client.iter_messages(reference).offset_id(offset_id).limit(page_size + 1);
        let mut messages = Vec::new();
        while let Some(message) = iter.next().await.map_err(|e| Error::Network(e.to_string()))? {
            messages.push(message);
        }
        let more = messages.len() > page_size;
        if more { messages.pop(); }
        messages.reverse();
        Ok(History { messages, more })
    }

    /// Send text only after explicit user action. The message returned by
    /// Telegram contains its server-assigned ID. A failed network request can
    /// have been accepted by the server, so callers must not blindly retry.
    pub async fn send_message(&self, peer: PeerId, text: &str) -> Result<Message, Error> {
        if text.trim().is_empty() { return Err(Error::Configuration("message text is empty".into())); }
        let reference = self.peer_ref(peer).await?;
        self.client.send_message(reference, text).await.map_err(|e| Error::Network(e.to_string()))
    }

    /// Edit one message owned by the user.
    pub async fn edit_message(&self, peer: PeerId, id: i32, text: &str) -> Result<(), Error> {
        if id <= 0 || text.trim().is_empty() {
            return Err(Error::Configuration("message id and text are required".into()));
        }
        let reference = self.peer_ref(peer).await?;
        self.client.edit_message(reference, id, text).await.map_err(|e| Error::Network(e.to_string()))
    }

    /// Mark a conversation read up to `max_id`; zero means all messages.
    pub async fn read_history(&self, peer: PeerId, max_id: i32) -> Result<(), Error> {
        if max_id < 0 { return Err(Error::Configuration("read offset must not be negative".into())); }
        let reference = self.peer_ref(peer).await?;
        if peer.kind() == PeerKind::Channel {
            self.client.invoke(&tl::functions::channels::ReadHistory { channel: reference.into(), max_id })
                .await.map_err(|e| Error::Network(e.to_string()))?;
        } else {
            self.client.invoke(&tl::functions::messages::ReadHistory { peer: reference.into(), max_id })
                .await.map_err(|e| Error::Network(e.to_string()))?;
        }
        Ok(())
    }

    /// Delete messages for both sides. For users and basic groups Telegram
    /// identifies messages by ID alone: callers must verify their origin.
    pub async fn delete_messages(&self, peer: PeerId, ids: &[i32]) -> Result<(), Error> {
        if ids.is_empty() || ids.len() > 100 || ids.iter().any(|&id| id <= 0) {
            return Err(Error::Configuration("provide 1 to 100 positive message IDs".into()));
        }
        let reference = self.peer_ref(peer).await?;
        // Non-channel message IDs are account-wide, not scoped by the request.
        // Ask the server for these IDs and verify every one belongs to the
        // requested peer before invoking the destructive operation.
        let messages = self.client.get_messages_by_id(reference, ids).await
            .map_err(|e| Error::Network(e.to_string()))?;
        if messages.len() != ids.len() || messages.iter().any(Option::is_none) {
            return Err(Error::State("message not found in the selected chat; nothing deleted".into()));
        }
        self.client.delete_messages(reference, ids).await.map_err(|e| Error::Network(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_bounded() {
        assert!(limit(0).is_err());
        assert_eq!(limit(1).unwrap(), 1);
        assert_eq!(limit(100).unwrap(), 100);
        assert!(limit(101).is_err());
    }
}
