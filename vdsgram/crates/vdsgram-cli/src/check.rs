//! Login-free connectivity check, separate from the legacy client backend.

use std::sync::Arc;
use std::time::Duration;

use grammers_client::{Client, SenderPool, tl};
use grammers_session::{storages::MemorySession, Session};
use vdsgram_android::Config;

pub fn run(config: &Config) -> Result<(), String> {
    // MemorySession's built-in addresses are production addresses. Never
    // silently contact production when the user requested the test network.
    if config.test_mode {
        return Err("the grammers connectivity check does not support test servers yet".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the network runtime: {e}"))?;
    runtime.block_on(async {
        let session = Arc::new(MemorySession::default());
        if config.dc_id != 0 {
            session.set_home_dc_id(config.dc_id).await.map_err(|e| e.to_string())?;
        }
        let SenderPool { runner, handle, updates: _updates } =
            SenderPool::new(session, config.api_id);
        let client = Client::new(handle.clone());
        let task = tokio::spawn(runner.run());
        let result = tokio::time::timeout(
            Duration::from_millis(config.timeout_ms),
            client.invoke(&tl::functions::help::GetConfig {}),
        ).await;
        handle.quit();
        // Do not wait indefinitely for a connection attempt to wind down.
        task.abort();
        let tl::enums::Config::Config(info) = result
            .map_err(|_| "Telegram connectivity check timed out".to_string())?
            .map_err(|e| format!("Telegram connectivity check failed: {e}"))?;
        if info.test_mode {
            return Err("Telegram returned test configuration for a production check".into());
        }
        println!("Telegram reachable: dc {}, server date {}, configuration expires {}", info.this_dc, info.date, info.expires);
        Ok(())
    })
}
