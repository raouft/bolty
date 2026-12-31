use bolty_model::events::CoreEvent;
use bolty_model::settings::Settings;

use super::Engine;
use crate::error::CoreResult;
use crate::store::meta;

impl Engine {
    pub async fn settings(&self) -> CoreResult<Settings> {
        Ok(self.inner().db.read(meta::settings).await?)
    }

    pub async fn set_settings(&self, settings: Settings) -> CoreResult<()> {
        self.inner()
            .db
            .write(move |tx| meta::set_settings(tx, &settings))
            .await?;
        self.inner().emit(CoreEvent::SettingsChanged);
        Ok(())
    }

    pub async fn signature(&self, account_id: &str) -> CoreResult<String> {
        let id = account_id.to_string();
        Ok(self
            .inner()
            .db
            .read(move |c| meta::signature(c, &id))
            .await?)
    }

    /// Trims `body`; a blank one removes the signature.
    pub async fn set_signature(&self, account_id: &str, body: &str) -> CoreResult<()> {
        let (id, body) = (account_id.to_string(), body.trim().to_string());
        self.inner()
            .db
            .write(move |tx| meta::set_signature(tx, &id, &body))
            .await?;
        self.inner().emit(CoreEvent::SettingsChanged);
        Ok(())
    }
}
