//! Telegram sponsored-message requests for the future broadcast-channel UI.
//!
//! Fetching advertisements alone does not make channel display compliant:
//! the host must render and label them, honor placement/timing and implement
//! view, click and reporting behavior. Broadcast channels remain disabled
//! in the Android bridge until that integration exists.

use grammers_client::tl;
use crate::{Error, PeerId, PeerKind, Telegram};

impl Telegram {
    /// Fetch the advertisements for a channel. This never sends a view or
    /// click event; those must correspond to an actual host UI interaction.
    pub async fn sponsored_messages(&self, peer: PeerId, message_id: Option<i32>) -> Result<tl::enums::messages::SponsoredMessages, Error> {
        if peer.kind() != PeerKind::Channel || message_id.is_some_and(|id| id <= 0) {
            return Err(Error::Configuration("a channel and a positive optional message ID are required".into()));
        }
        let peer = self.peer_ref(peer).await?;
        self.client.invoke(&tl::functions::messages::GetSponsoredMessages { peer: peer.into(), msg_id: message_id })
            .await.map_err(|e| Error::Network(e.to_string()))
    }

    /// Tell Telegram that the host actually displayed this sponsored message.
    pub async fn view_sponsored_message(&self, random_id: Vec<u8>) -> Result<(), Error> {
        if random_id.is_empty() { return Err(Error::Configuration("sponsored message ID is empty".into())); }
        self.client.invoke(&tl::functions::messages::ViewSponsoredMessage { random_id })
            .await.map_err(|e| Error::Network(e.to_string()))?;
        Ok(())
    }

    /// Report an actual user click; never invoke this automatically.
    pub async fn click_sponsored_message(&self, random_id: Vec<u8>, media: bool, fullscreen: bool) -> Result<(), Error> {
        if random_id.is_empty() { return Err(Error::Configuration("sponsored message ID is empty".into())); }
        self.client.invoke(&tl::functions::messages::ClickSponsoredMessage { media, fullscreen, random_id })
            .await.map_err(|e| Error::Network(e.to_string()))?;
        Ok(())
    }

    /// Request or submit a report for a sponsored message. Empty `option`
    /// requests the list of reporting reasons; no report is submitted until
    /// the user selects one.
    pub async fn report_sponsored_message(&self, random_id: Vec<u8>, option: Vec<u8>) -> Result<tl::enums::channels::SponsoredMessageReportResult, Error> {
        if random_id.is_empty() { return Err(Error::Configuration("sponsored message ID is empty".into())); }
        self.client.invoke(&tl::functions::messages::ReportSponsoredMessage { random_id, option })
            .await.map_err(|e| Error::Network(e.to_string()))
    }
}
