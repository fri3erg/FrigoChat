//! Linked devices the user trusts, from their phone, to ask the assistant as the phone does.

use anyhow::Result;
use frigo_core::db::kv;
use frigo_core::model::{Message, Origin};
use frigo_core::unix_now;
use serde::{Deserialize, Serialize};

use crate::Agent;

const TRUSTED: &str = "agent.trusted";
/// WhatsApp may give the number of a removed device to the next one linked: trust ends, and the phone is asked again.
pub const TRUST_SECS: i64 = 30 * 86_400;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trusted {
    /// WhatsApp's number for the device.
    pub device: u16,
    pub since: i64,
    pub until: i64,
}

/// The devices that count as the user, read once for many messages.
pub(crate) struct Vouched(Vec<u16>);

impl Vouched {
    /// A trusted device's message counts as one written on the phone.
    pub fn apply(&self, m: &mut Message) {
        if let Some(Origin::Device(number)) = m.origin
            && self.0.contains(&number)
        {
            m.origin = Some(Origin::Phone);
        }
    }

    pub fn applied(&self, mut m: Message) -> Message {
        self.apply(&mut m);
        m
    }
}

impl Agent {
    /// The devices trusted now.
    pub fn trusted_devices(&self) -> Result<Vec<Trusted>> {
        let now = unix_now();
        let all: Vec<Trusted> = self.runtime.with_writer(|conn| {
            Ok(kv::get(conn, TRUSTED)?
                .and_then(|v| serde_json::from_slice(&v).ok())
                .unwrap_or_default())
        })?;
        Ok(all.into_iter().filter(|t| t.until > now).collect())
    }

    /// Trusts a device for 30 days from `at`.
    pub fn trust_device(&self, device: u16, at: i64) -> Result<()> {
        let mut all = self.trusted_devices()?;
        all.retain(|t| t.device != device);
        all.push(Trusted {
            device,
            since: at,
            until: at + TRUST_SECS,
        });
        all.sort_by_key(|t| t.device);
        self.save_trusted(&all)
    }

    pub fn forget_device(&self, device: u16) -> Result<()> {
        let mut all = self.trusted_devices()?;
        all.retain(|t| t.device != device);
        self.save_trusted(&all)?;
        self.log_as(
            "user",
            "forget device",
            None,
            format!("device {device}"),
            "ok",
        );
        Ok(())
    }

    fn save_trusted(&self, all: &[Trusted]) -> Result<()> {
        let value = serde_json::to_vec(all)?;
        self.runtime
            .with_writer(|conn| kv::put(conn, TRUSTED, &value))
    }

    pub(crate) fn vouched(&self) -> Vouched {
        let trusted = self.trusted_devices().unwrap_or_default();
        Vouched(trusted.iter().map(|t| t.device).collect())
    }
}
