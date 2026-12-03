//! Typed calls of the Telegram API.
//!
//! The requests themselves are generated into `vdsgram-api`; this module
//! wraps them the way the server expects them on a new connection
//! (`initConnection` and `invokeWithLayer`) and offers the handful of calls
//! a messenger needs: sign in, list chats, read and send messages.

use vdsgram_api::functions::{self, InitConnection, InvokeWithLayer};
use vdsgram_api::{objects, types};
use vdsgram_tl::{to_bytes, Encodable};

use crate::error::ClientError;
use crate::net::Client;
use crate::transport::ByteStream;

/// The API layer this client speaks (`TLRPC.LAYER` of the reference client).
pub const LAYER: i32 = 235;

/// Who the client claims to be in `initConnection`.
///
/// `api_id` and `api_hash` are the credentials of the application from
/// <https://my.telegram.org>. They are deliberately empty by default: every
/// client has to use its own pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub api_id: i32,
    pub api_hash: String,
    pub device_model: String,
    pub system_version: String,
    pub app_version: String,
    pub system_lang_code: String,
    pub lang_pack: String,
    pub lang_code: String,
}

impl Default for AppInfo {
    fn default() -> Self {
        AppInfo {
            api_id: 0,
            api_hash: String::new(),
            device_model: "VDSgram".to_string(),
            system_version: "Android".to_string(),
            app_version: "0.1.0".to_string(),
            system_lang_code: "en".to_string(),
            lang_pack: String::new(),
            lang_code: "en".to_string(),
        }
    }
}

/// `invokeWithLayer` around a query.
pub fn wrap_layer<R: Encodable + Clone>(query: &R) -> Vec<u8> {
    to_bytes(&InvokeWithLayer { layer: LAYER, query: query.clone() })
}

/// `initConnection` around `invokeWithLayer` around a query: the first
/// request of every connection.
pub fn wrap_init_connection<R: Encodable + Clone>(app: &AppInfo, query: &R) -> Vec<u8> {
    to_bytes(&InitConnection {
        api_id: app.api_id,
        device_model: app.device_model.clone(),
        system_version: app.system_version.clone(),
        app_version: app.app_version.clone(),
        system_lang_code: app.system_lang_code.clone(),
        lang_pack: app.lang_pack.clone(),
        lang_code: app.lang_code.clone(),
        proxy: None,
        params: None,
        query: InvokeWithLayer { layer: LAYER, query: query.clone() },
    })
}

/// The default settings of `auth.sendCode`: the code is delivered by the
/// Telegram app or by SMS.
pub fn default_code_settings() -> types::CodeSettings {
    objects::CodeSettings {
        allow_flashcall: false,
        current_number: false,
        allow_app_hash: false,
        allow_missed_call: false,
        allow_firebase: false,
        unknown_number: false,
        logout_tokens: None,
        token: None,
        app_sandbox: None,
    }
    .into()
}

impl<S: ByteStream> Client<S> {
    /// `help.getConfig`: the datacenters and limits of the account.
    pub fn get_config(&mut self) -> Result<objects::Config, ClientError> {
        match self.invoke(&functions::help::GetConfig {})? {
            types::Config::Config(config) => Ok(config),
        }
    }

    /// `help.getNearestDc`
    pub fn get_nearest_dc(&mut self) -> Result<types::NearestDc, ClientError> {
        self.invoke(&functions::help::GetNearestDc {})
    }

    /// `auth.sendCode`: asks for a login code for `phone_number`.
    pub fn send_code(&mut self, phone_number: &str) -> Result<types::auth::SentCode, ClientError> {
        let request = functions::auth::SendCode {
            phone_number: phone_number.to_string(),
            api_id: self.app().api_id,
            api_hash: self.app().api_hash.clone(),
            settings: default_code_settings(),
        };
        self.invoke(&request)
    }

    /// `auth.signIn` with the code the user received.
    pub fn sign_in(
        &mut self,
        phone_number: &str,
        phone_code_hash: &str,
        code: &str,
    ) -> Result<types::auth::Authorization, ClientError> {
        self.invoke(&functions::auth::SignIn {
            phone_number: phone_number.to_string(),
            phone_code_hash: phone_code_hash.to_string(),
            phone_code: Some(code.to_string()),
            email_verification: None,
        })
    }

    /// `auth.signUp` for a phone number that has no account yet.
    pub fn sign_up(
        &mut self,
        phone_number: &str,
        phone_code_hash: &str,
        first_name: &str,
        last_name: &str,
    ) -> Result<types::auth::Authorization, ClientError> {
        self.invoke(&functions::auth::SignUp {
            no_joined_notifications: false,
            phone_number: phone_number.to_string(),
            phone_code_hash: phone_code_hash.to_string(),
            first_name: first_name.to_string(),
            last_name: last_name.to_string(),
        })
    }

    /// `auth.logOut`
    pub fn log_out(&mut self) -> Result<types::auth::LoggedOut, ClientError> {
        self.invoke(&functions::auth::LogOut {})
    }

    /// `updates.getState`: the `pts`, `qts`, `date` and `seq` of the account.
    pub fn get_state(&mut self) -> Result<types::updates::State, ClientError> {
        self.invoke(&functions::updates::GetState {})
    }

    /// `updates.getDifference`
    pub fn get_difference(
        &mut self,
        pts: i32,
        date: i32,
        qts: i32,
    ) -> Result<types::updates::Difference, ClientError> {
        self.invoke(&functions::updates::GetDifference {
            pts,
            pts_limit: None,
            pts_total_limit: None,
            date,
            qts,
            qts_limit: None,
        })
    }

    /// `messages.getDialogs`: the most recent chats.
    pub fn get_dialogs(&mut self, limit: i32) -> Result<types::messages::Dialogs, ClientError> {
        self.invoke(&functions::messages::GetDialogs {
            exclude_pinned: false,
            folder_id: None,
            offset_date: 0,
            offset_id: 0,
            offset_peer: objects::InputPeerEmpty {}.into(),
            limit,
            hash: 0,
        })
    }

    /// `messages.getHistory`: the newest messages of a chat.
    pub fn get_history(
        &mut self,
        peer: types::InputPeer,
        limit: i32,
    ) -> Result<types::messages::Messages, ClientError> {
        self.invoke(&functions::messages::GetHistory {
            peer,
            offset_id: 0,
            offset_date: 0,
            add_offset: 0,
            limit,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
    }

    /// `messages.sendMessage`: sends a plain text message.
    pub fn send_message(
        &mut self,
        peer: types::InputPeer,
        text: &str,
        random_id: i64,
    ) -> Result<types::Updates, ClientError> {
        self.invoke(&functions::messages::SendMessage {
            no_webpage: false,
            silent: false,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer,
            reply_to: None,
            message: text.to_string(),
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        })
    }

    /// `messages.readHistory`
    pub fn read_history(
        &mut self,
        peer: types::InputPeer,
        max_id: i32,
    ) -> Result<types::messages::AffectedMessages, ClientError> {
        self.invoke(&functions::messages::ReadHistory { peer, max_id })
    }

    /// `messages.deleteMessages`
    pub fn delete_messages(
        &mut self,
        revoke: bool,
        ids: Vec<i32>,
    ) -> Result<types::messages::AffectedMessages, ClientError> {
        self.invoke(&functions::messages::DeleteMessages { revoke, id: ids })
    }

    /// `messages.getChats`
    pub fn get_chats(&mut self, ids: Vec<i64>) -> Result<types::messages::Chats, ClientError> {
        self.invoke(&functions::messages::GetChats { id: ids })
    }

    /// `users.getUsers`
    pub fn get_users(&mut self, ids: Vec<types::InputUser>) -> Result<Vec<types::User>, ClientError> {
        self.invoke(&functions::users::GetUsers { id: ids })
    }

    /// `users.getFullUser`
    pub fn get_full_user(
        &mut self,
        id: types::InputUser,
    ) -> Result<types::users::UserFull, ClientError> {
        self.invoke(&functions::users::GetFullUser { id })
    }

    /// `contacts.getContacts`
    pub fn get_contacts(&mut self) -> Result<types::contacts::Contacts, ClientError> {
        self.invoke(&functions::contacts::GetContacts { hash: 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains(haystack: &[u8], needle: u32) -> bool {
        haystack.windows(4).any(|window| window == needle.to_le_bytes())
    }

    #[test]
    fn the_layer_matches_the_reference_client() {
        assert_eq!(LAYER, 235);
    }

    #[test]
    fn the_default_identity_is_vdsgram_and_has_no_credentials() {
        let app = AppInfo::default();
        assert_eq!(app.device_model, "VDSgram");
        assert_eq!(app.system_version, "Android");
        assert_eq!(app.api_id, 0);
        assert!(app.api_hash.is_empty());
    }

    #[test]
    fn queries_are_wrapped_in_the_right_order() {
        let query = functions::help::GetConfig {};
        let layered = wrap_layer(&query);
        assert_eq!(&layered[..4], &0xda9b_0d0du32.to_le_bytes());
        assert_eq!(&layered[4..8], &LAYER.to_le_bytes());
        assert_eq!(&layered[8..], &to_bytes(&query)[..]);

        let app = AppInfo { api_id: 12345, api_hash: "hash".to_string(), ..AppInfo::default() };
        let body = wrap_init_connection(&app, &query);
        assert_eq!(&body[..4], &0xc1cd_5ea9u32.to_le_bytes());
        // flags = 0 (no proxy, no params), then api_id
        assert_eq!(&body[4..8], &0u32.to_le_bytes());
        assert_eq!(&body[8..12], &12345i32.to_le_bytes());
        assert!(contains(&body, 0xda9b_0d0d), "invokeWithLayer is missing");
        assert!(contains(&body, 0xc4f9_186b), "help.getConfig is missing");
        // The query comes last.
        assert_eq!(&body[body.len() - 4..], &0xc4f9_186bu32.to_le_bytes());
        // The device model is part of the request.
        assert!(body.windows(7).any(|w| w == b"VDSgram"));
    }

    #[test]
    fn code_settings_are_conservative() {
        let settings = match default_code_settings() {
            types::CodeSettings::CodeSettings(settings) => settings,
        };
        assert!(!settings.allow_flashcall);
        assert!(!settings.allow_missed_call);
        assert!(settings.token.is_none());
        assert!(settings.logout_tokens.is_none());
    }
}
