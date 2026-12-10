//! The WhatsApp session, stored in the app's database with every private or session key encrypted.
//!
//! Wraps the library's own SQLite store. Key material is encrypted on the way in and decrypted on the way
//! out; everything else is passed through.
//!
//! Every method of the storage traits must be forwarded here, including those with a default: the
//! defaults do nothing, so a missing one loses data silently.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, anyhow};
use async_trait::async_trait;
use bytes::Bytes;
use frigo_core::{crypto, db, db::kv};
use rusqlite::Connection;
use whatsapp_rust::store::error::{Result, StoreError};
use whatsapp_rust::store::{SqliteStore, traits::*};
use whatsapp_rust::wacore;
use whatsapp_rust::wacore::appstate::{hash::HashState, processor::AppStateMutationMAC};
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::types::labels::{ChatLabelsView, LabelCommit};

/// This app links one account, which the library's store calls device 1.
const DEVICE_ID: i32 = 1;
const DEVICE_KEY: &str = "wa.device";

pub struct EncryptedStore {
    inner: SqliteStore,
    db: Mutex<Connection>,
    /// Throwaway keys written to the library's device table in place of the real ones.
    decoy: Device,
}

impl EncryptedStore {
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        let db = db::open(path)?;
        let url = path
            .to_str()
            .context("the data folder's path is not valid Unicode")?;
        let inner = SqliteStore::open(url).await?;
        Ok(Self {
            inner,
            db: Mutex::new(db),
            decoy: Device::new(),
        })
    }

    /// Forgets the linked account, so the next connection asks for a QR code.
    pub async fn clear(&self) -> anyhow::Result<()> {
        kv::remove(&self.db(), DEVICE_KEY)?;
        if self.inner.exists().await? {
            self.inner.database().remove_device(DEVICE_ID).await?;
        }
        Ok(())
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn secret_device(&self) -> Result<Option<Device>> {
        let json = kv::get_secret(&self.db(), DEVICE_KEY).map_err(db_error)?;
        json.map(|json| {
            serde_json::from_slice(&json).map_err(|e| StoreError::Serialization(Box::new(e)))
        })
        .transpose()
    }
}

fn db_error(e: anyhow::Error) -> StoreError {
    StoreError::Database(e.into())
}

fn seal(plain: &[u8]) -> Result<Vec<u8>> {
    crypto::protect(plain).map_err(db_error)
}

fn unseal(sealed: &[u8]) -> Result<Vec<u8>> {
    crypto::unprotect(sealed).map_err(db_error)
}

fn seal_all<K: Clone>(rows: &[(K, Bytes)]) -> Result<Vec<(K, Bytes)>> {
    rows.iter()
        .map(|(key, plain)| Ok((key.clone(), seal(plain)?.into())))
        .collect()
}

fn unseal_all<K, V: AsRef<[u8]> + From<Vec<u8>>>(rows: Vec<(K, V)>) -> Result<Vec<(K, V)>> {
    rows.into_iter()
        .map(|(key, sealed)| Ok((key, unseal(sealed.as_ref())?.into())))
        .collect()
}

#[async_trait]
impl SignalStore for EncryptedStore {
    async fn put_identity(&self, address: &str, key: [u8; 32]) -> Result<()> {
        self.inner.put_identity(address, key).await
    }
    async fn put_identities_batch(&self, identities: &[(Arc<str>, [u8; 32])]) -> Result<()> {
        self.inner.put_identities_batch(identities).await
    }
    async fn load_identity(&self, address: &str) -> Result<Option<[u8; 32]>> {
        self.inner.load_identity(address).await
    }
    async fn load_identities_batch(
        &self,
        addresses: &[Arc<str>],
    ) -> Result<Option<Vec<(Arc<str>, [u8; 32])>>> {
        self.inner.load_identities_batch(addresses).await
    }
    async fn delete_identity(&self, address: &str) -> Result<()> {
        self.inner.delete_identity(address).await
    }
    async fn delete_identities_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        self.inner.delete_identities_batch(addresses).await
    }
    async fn get_session(&self, address: &str) -> Result<Option<Bytes>> {
        self.inner
            .get_session(address)
            .await?
            .map(|s| unseal(&s).map(Bytes::from))
            .transpose()
    }
    async fn put_session(&self, address: &str, session: &[u8]) -> Result<()> {
        self.inner.put_session(address, &seal(session)?).await
    }
    async fn put_sessions_batch(&self, sessions: &[(Arc<str>, Bytes)]) -> Result<()> {
        self.inner.put_sessions_batch(&seal_all(sessions)?).await
    }
    async fn get_sessions_batch(&self, addresses: &[Arc<str>]) -> Result<Vec<(Arc<str>, Bytes)>> {
        unseal_all(self.inner.get_sessions_batch(addresses).await?)
    }
    async fn delete_session(&self, address: &str) -> Result<()> {
        self.inner.delete_session(address).await
    }
    async fn delete_sessions_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        self.inner.delete_sessions_batch(addresses).await
    }
    async fn has_session(&self, address: &str) -> Result<bool> {
        self.inner.has_session(address).await
    }
    async fn has_signal_state_for_user(&self, user: &str) -> Result<bool> {
        self.inner.has_signal_state_for_user(user).await
    }
    async fn get_signal_addresses_for_user(&self, user: &str) -> Result<Vec<Arc<str>>> {
        self.inner.get_signal_addresses_for_user(user).await
    }
    async fn store_prekey(&self, id: u32, record: &[u8], uploaded: bool) -> Result<()> {
        self.inner.store_prekey(id, &seal(record)?, uploaded).await
    }
    async fn store_prekeys_batch(&self, keys: &[(u32, Bytes)], uploaded: bool) -> Result<()> {
        self.inner
            .store_prekeys_batch(&seal_all(keys)?, uploaded)
            .await
    }
    async fn store_packed_prekeys(&self, keys: PackedPreKeys, uploaded: bool) -> Result<()> {
        let sealed = keys
            .records()
            .map(|(id, plain)| Ok((id, seal(plain)?.into())))
            .collect::<Result<Vec<_>>>()?;
        self.inner.store_prekeys_batch(&sealed, uploaded).await
    }
    async fn load_prekey(&self, id: u32) -> Result<Option<Bytes>> {
        self.inner
            .load_prekey(id)
            .await?
            .map(|k| unseal(&k).map(Bytes::from))
            .transpose()
    }
    async fn load_prekeys_batch(&self, ids: &[u32]) -> Result<Vec<(u32, Bytes)>> {
        unseal_all(self.inner.load_prekeys_batch(ids).await?)
    }
    async fn mark_prekeys_uploaded(&self, ids: &[u32]) -> Result<()> {
        self.inner.mark_prekeys_uploaded(ids).await
    }
    async fn remove_prekey(&self, id: u32) -> Result<()> {
        self.inner.remove_prekey(id).await
    }
    async fn remove_prekeys_batch(&self, ids: &[u32]) -> Result<()> {
        self.inner.remove_prekeys_batch(ids).await
    }
    async fn get_max_prekey_id(&self) -> Result<u32> {
        self.inner.get_max_prekey_id().await
    }
    async fn store_signed_prekey(&self, id: u32, record: &[u8]) -> Result<()> {
        self.inner.store_signed_prekey(id, &seal(record)?).await
    }
    async fn load_signed_prekey(&self, id: u32) -> Result<Option<Vec<u8>>> {
        self.inner
            .load_signed_prekey(id)
            .await?
            .map(|k| unseal(&k))
            .transpose()
    }
    async fn load_all_signed_prekeys(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        unseal_all(self.inner.load_all_signed_prekeys().await?)
    }
    async fn remove_signed_prekey(&self, id: u32) -> Result<()> {
        self.inner.remove_signed_prekey(id).await
    }
    async fn put_sender_key(&self, address: &str, record: &[u8]) -> Result<()> {
        self.inner.put_sender_key(address, &seal(record)?).await
    }
    async fn put_sender_keys_batch(&self, sender_keys: &[(Arc<str>, Bytes)]) -> Result<()> {
        self.inner
            .put_sender_keys_batch(&seal_all(sender_keys)?)
            .await
    }
    async fn get_sender_key(&self, address: &str) -> Result<Option<Vec<u8>>> {
        self.inner
            .get_sender_key(address)
            .await?
            .map(|k| unseal(&k))
            .transpose()
    }
    async fn delete_sender_key(&self, address: &str) -> Result<()> {
        self.inner.delete_sender_key(address).await
    }
    async fn delete_sender_keys_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        self.inner.delete_sender_keys_batch(addresses).await
    }
}

#[async_trait]
impl AppSyncStore for EncryptedStore {
    async fn get_sync_key(&self, key_id: &[u8]) -> Result<Option<AppStateSyncKey>> {
        let Some(mut key) = self.inner.get_sync_key(key_id).await? else {
            return Ok(None);
        };
        let mut key_data = unseal(&key.fingerprint)?;
        key.fingerprint = key_data.split_off(key.key_data.len().min(key_data.len()));
        key.key_data = key_data;
        Ok(Some(key))
    }
    async fn set_sync_key(&self, key_id: &[u8], mut key: AppStateSyncKey) -> Result<()> {
        // The library drops keys of any other length, so the encrypted key goes in the fingerprint,
        // which can be of any length, and zeros take its place.
        key.fingerprint = seal(&[&key.key_data[..], &key.fingerprint].concat())?;
        key.key_data.fill(0);
        self.inner.set_sync_key(key_id, key).await
    }
    async fn get_version(&self, name: &str) -> Result<Option<HashState>> {
        self.inner.get_version(name).await
    }
    async fn delete_version(&self, name: &str) -> Result<()> {
        self.inner.delete_version(name).await
    }
    async fn set_version(&self, name: &str, state: HashState) -> Result<()> {
        self.inner.set_version(name, state).await
    }
    async fn put_mutation_macs(
        &self,
        name: &str,
        version: u64,
        mutations: &[AppStateMutationMAC],
    ) -> Result<()> {
        self.inner.put_mutation_macs(name, version, mutations).await
    }
    async fn get_mutation_mac(&self, name: &str, index_mac: &[u8]) -> Result<Option<Vec<u8>>> {
        self.inner.get_mutation_mac(name, index_mac).await
    }
    async fn get_mutation_macs(
        &self,
        name: &str,
        index_macs: &[[u8; 32]],
    ) -> Result<std::collections::HashMap<[u8; 32], Vec<u8>>> {
        self.inner.get_mutation_macs(name, index_macs).await
    }
    async fn delete_mutation_macs(&self, name: &str, index_macs: &[Vec<u8>]) -> Result<()> {
        self.inner.delete_mutation_macs(name, index_macs).await
    }
    async fn commit_patch(
        &self,
        name: &str,
        state: HashState,
        removed_index_macs: &[Vec<u8>],
        added: &[AppStateMutationMAC],
    ) -> Result<()> {
        self.inner
            .commit_patch(name, state, removed_index_macs, added)
            .await
    }
    async fn clear_mutation_macs(&self, name: &str) -> Result<()> {
        self.inner.clear_mutation_macs(name).await
    }
    async fn get_latest_sync_key_id(&self) -> Result<Option<Vec<u8>>> {
        self.inner.get_latest_sync_key_id().await
    }
    async fn commit_patch_with_labels(
        &self,
        name: &str,
        state: HashState,
        removed_index_macs: &[Vec<u8>],
        added: &[AppStateMutationMAC],
        label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        self.inner
            .commit_patch_with_labels(name, state, removed_index_macs, added, label_commit)
            .await
    }
    async fn commit_snapshot_with_labels(
        &self,
        name: &str,
        state: HashState,
        mutation_macs: &[AppStateMutationMAC],
        label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        self.inner
            .commit_snapshot_with_labels(name, state, mutation_macs, label_commit)
            .await
    }
    async fn set_version_with_labels(
        &self,
        name: &str,
        state: HashState,
        label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        self.inner
            .set_version_with_labels(name, state, label_commit)
            .await
    }
    async fn read_chat_labels(&self) -> Result<ChatLabelsView> {
        self.inner.read_chat_labels().await
    }
}

#[async_trait]
impl ProtocolStore for EncryptedStore {
    async fn get_sender_key_devices(&self, group_jid: &str) -> Result<Vec<(String, bool)>> {
        self.inner.get_sender_key_devices(group_jid).await
    }
    async fn set_sender_key_status(&self, group_jid: &str, entries: &[(&str, bool)]) -> Result<()> {
        self.inner.set_sender_key_status(group_jid, entries).await
    }
    async fn clear_sender_key_devices(&self, group_jid: &str) -> Result<()> {
        self.inner.clear_sender_key_devices(group_jid).await
    }
    async fn delete_sender_key_device_rows(&self, device_jids: &[&str]) -> Result<()> {
        self.inner.delete_sender_key_device_rows(device_jids).await
    }
    async fn clear_all_sender_key_devices(&self) -> Result<()> {
        self.inner.clear_all_sender_key_devices().await
    }
    async fn get_lid_mapping(&self, lid: &str) -> Result<Option<LidPnMappingEntry>> {
        self.inner.get_lid_mapping(lid).await
    }
    async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> {
        self.inner.get_pn_mapping(phone).await
    }
    async fn put_lid_mapping(&self, entry: &LidPnMappingEntry) -> Result<()> {
        self.inner.put_lid_mapping(entry).await
    }
    async fn put_lid_mappings(&self, entries: &[LidPnMappingEntry]) -> Result<()> {
        self.inner.put_lid_mappings(entries).await
    }
    async fn get_all_lid_mappings(&self) -> Result<Vec<LidPnMappingEntry>> {
        self.inner.get_all_lid_mappings().await
    }
    async fn save_base_key(&self, address: &str, message_id: &str, base_key: &[u8]) -> Result<()> {
        self.inner
            .save_base_key(address, message_id, base_key)
            .await
    }
    async fn has_same_base_key(
        &self,
        address: &str,
        message_id: &str,
        current_base_key: &[u8],
    ) -> Result<bool> {
        self.inner
            .has_same_base_key(address, message_id, current_base_key)
            .await
    }
    async fn delete_base_key(&self, address: &str, message_id: &str) -> Result<()> {
        self.inner.delete_base_key(address, message_id).await
    }
    async fn delete_expired_base_keys(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.inner.delete_expired_base_keys(cutoff_timestamp).await
    }
    async fn update_device_list(&self, record: DeviceListRecord) -> Result<()> {
        self.inner.update_device_list(record).await
    }
    async fn update_device_lists(&self, records: Vec<DeviceListRecord>) -> Result<()> {
        self.inner.update_device_lists(records).await
    }
    async fn get_devices(&self, user: &str) -> Result<Option<DeviceListRecord>> {
        self.inner.get_devices(user).await
    }
    async fn get_devices_batch(&self, users: &[&str]) -> Result<Vec<DeviceListRecord>> {
        self.inner.get_devices_batch(users).await
    }
    async fn delete_devices(&self, user: &str) -> Result<()> {
        self.inner.delete_devices(user).await
    }
    async fn get_group_metadata(&self, group_jid: &str) -> Result<Option<Vec<u8>>> {
        self.inner.get_group_metadata(group_jid).await
    }
    async fn put_group_metadata(&self, group_jid: &str, blob: &[u8]) -> Result<()> {
        self.inner.put_group_metadata(group_jid, blob).await
    }
    async fn delete_group_metadata(&self, group_jid: &str) -> Result<()> {
        self.inner.delete_group_metadata(group_jid).await
    }
    async fn get_tc_token(&self, jid: &str) -> Result<Option<TcTokenEntry>> {
        self.inner.get_tc_token(jid).await
    }
    async fn get_tc_tokens(&self, jids: &[String]) -> Result<Vec<Option<TcTokenEntry>>> {
        self.inner.get_tc_tokens(jids).await
    }
    async fn put_tc_token(&self, jid: &str, entry: &TcTokenEntry) -> Result<()> {
        self.inner.put_tc_token(jid, entry).await
    }
    async fn delete_tc_token(&self, jid: &str) -> Result<()> {
        self.inner.delete_tc_token(jid).await
    }
    async fn get_all_tc_token_jids(&self) -> Result<Vec<String>> {
        self.inner.get_all_tc_token_jids().await
    }
    async fn delete_expired_tc_tokens(&self, token_cutoff: i64, sender_cutoff: i64) -> Result<u32> {
        self.inner
            .delete_expired_tc_tokens(token_cutoff, sender_cutoff)
            .await
    }
    async fn touch_tc_token_sender_timestamp(
        &self,
        jid: &str,
        sender_timestamp: i64,
    ) -> Result<()> {
        self.inner
            .touch_tc_token_sender_timestamp(jid, sender_timestamp)
            .await
    }
    async fn store_received_tc_token(
        &self,
        jid: &str,
        token: &[u8],
        token_timestamp: i64,
    ) -> Result<()> {
        self.inner
            .store_received_tc_token(jid, token, token_timestamp)
            .await
    }
    async fn store_sent_message(
        &self,
        chat_jid: &str,
        message_id: &str,
        payload: &[u8],
    ) -> Result<()> {
        self.inner
            .store_sent_message(chat_jid, message_id, payload)
            .await
    }
    async fn get_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        self.inner.get_sent_message(chat_jid, message_id).await
    }
    async fn take_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        self.inner.take_sent_message(chat_jid, message_id).await
    }
    async fn delete_expired_sent_messages(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.inner
            .delete_expired_sent_messages(cutoff_timestamp)
            .await
    }
    async fn store_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
        message: &[u8],
    ) -> Result<()> {
        self.inner
            .store_pending_inbound(chat, sender, id, message)
            .await
    }
    async fn get_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>> {
        self.inner.get_pending_inbound(chat, sender, id).await
    }
    async fn delete_pending_inbound(&self, chat: &str, sender: &str, id: &str) -> Result<()> {
        self.inner.delete_pending_inbound(chat, sender, id).await
    }
    async fn delete_expired_pending_inbound(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.inner
            .delete_expired_pending_inbound(cutoff_timestamp)
            .await
    }
    async fn read_pending_inbound_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<PendingInboundRecord>> {
        self.inner
            .read_pending_inbound_bounded(key, max_bytes, lease)
            .await
    }
    async fn read_pending_inbound_group_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<(String, PendingInboundRecord)>> {
        self.inner
            .read_pending_inbound_group_bounded(key, max_bytes, lease)
            .await
    }
    async fn replace_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        replacement: PendingInboundPayload,
        max_bytes: usize,
    ) -> Result<PendingInboundMutation> {
        self.inner
            .replace_pending_inbound_if(key, expected, replacement, max_bytes)
            .await
    }
    fn supports_pending_insert_batch(&self) -> bool {
        self.inner.supports_pending_insert_batch()
    }
    async fn insert_pending_batch_if_missing(
        &self,
        rows: &[(PendingInboundKey<'_>, &PendingInboundPayload)],
        max_bytes: usize,
    ) -> Result<PendingInboundMutation> {
        self.inner
            .insert_pending_batch_if_missing(rows, max_bytes)
            .await
    }
    async fn delete_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<PendingInboundMutation> {
        self.inner
            .delete_pending_inbound_if(key, expected, max_bytes, lease)
            .await
    }
    async fn delete_pending_inbound_batch_if(
        &self,
        rows: &[(PendingInboundKey<'_>, PendingInboundRevision)],
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<PendingInboundMutation>> {
        self.inner
            .delete_pending_inbound_batch_if(rows, max_bytes, lease)
            .await
    }
    async fn store_pending_inbound_batch(&self, rows: &[PendingInboundRow<'_>]) -> Result<()> {
        self.inner.store_pending_inbound_batch(rows).await
    }
    async fn delete_pending_inbound_batch(&self, keys: &[PendingInboundKey<'_>]) -> Result<()> {
        self.inner.delete_pending_inbound_batch(keys).await
    }
}

#[async_trait]
impl MsgSecretStore for EncryptedStore {
    async fn put_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
        secret: &[u8; wacore::reporting_token::MESSAGE_SECRET_SIZE],
    ) -> Result<()> {
        self.inner
            .put_msg_secret(chat, sender, msg_id, secret)
            .await
    }
    async fn put_msg_secrets(&self, entries: Vec<MsgSecretEntry>) -> Result<usize> {
        self.inner.put_msg_secrets(entries).await
    }
    async fn get_stored_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
    ) -> Result<Option<StoredMessageSecret>> {
        self.inner.get_stored_msg_secret(chat, sender, msg_id).await
    }
    async fn get_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
    ) -> Result<Option<Vec<u8>>> {
        self.inner.get_msg_secret(chat, sender, msg_id).await
    }
    async fn delete_expired_msg_secrets(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.inner
            .delete_expired_msg_secrets(cutoff_timestamp)
            .await
    }
}

#[async_trait]
impl DeviceStore for EncryptedStore {
    async fn save(&self, device: &Device) -> Result<()> {
        let json =
            serde_json::to_vec(device).map_err(|e| StoreError::Serialization(Box::new(e)))?;
        kv::put_secret(&self.db(), DEVICE_KEY, &json).map_err(db_error)?;
        // The library's other tables hang off its device row, so that row must exist, without the keys.
        let mut public = device.clone();
        public.noise_key = self.decoy.noise_key.clone();
        public.identity_key = self.decoy.identity_key.clone();
        public.signed_pre_key = self.decoy.signed_pre_key.clone();
        public.signed_pre_key_signature = self.decoy.signed_pre_key_signature;
        public.adv_secret_key = self.decoy.adv_secret_key;
        self.inner.save(&public).await
    }
    async fn initialize_mobile_device(&self, device: &wacore::store::Device) -> Result<()> {
        self.inner.initialize_mobile_device(device).await
    }
    async fn load(&self) -> Result<Option<Device>> {
        let Some(mut device) = self.secret_device()? else {
            return Ok(None);
        };
        // These are not serialized; the library's store supplies their defaults.
        if let Some(public) = self.inner.load().await? {
            device.device_props = public.device_props;
            device.client_profile = public.client_profile;
        }
        Ok(Some(device))
    }
    async fn exists(&self) -> Result<bool> {
        Ok(self.inner.exists().await? && self.secret_device()?.is_some())
    }
    async fn create(&self) -> Result<i32> {
        // A row without its keys is useless: start over.
        self.clear().await.map_err(|e| db_error(anyhow!(e)))?;
        let id = self.inner.create().await?;
        self.save(&Device::new()).await?;
        Ok(id)
    }
    async fn snapshot_db(&self, name: &str, extra_content: Option<&[u8]>) -> Result<()> {
        self.inner.snapshot_db(name, extra_content).await
    }
    async fn resource_report(&self) -> wacore::stats::StorageResourceReport {
        self.inner.resource_report().await
    }
    async fn maintenance(&self) -> Result<()> {
        self.inner.maintenance().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// The database and its write-ahead log, which is where fresh writes land.
    fn files(dir: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            all.extend(std::fs::read(entry.unwrap().path()).unwrap());
        }
        all
    }

    const SYNC_KEY: &[u8; 32] = b"PLAIN-sync-key-of-32-bytes-long!";

    async fn store_everything(store: &EncryptedStore) {
        let b = Bytes::from_static;
        store.put_session("a", b"PLAIN-session").await.unwrap();
        store
            .put_sessions_batch(&[("b".into(), b(b"PLAIN-session-batch"))])
            .await
            .unwrap();
        store.store_prekey(1, b"PLAIN-prekey", false).await.unwrap();
        store
            .store_prekeys_batch(&[(2, b(b"PLAIN-prekey-batch"))], false)
            .await
            .unwrap();
        let packed =
            PackedPreKeys::new(3, b(b"PLAIN-packed-1PLAIN-packed-2"), vec![14, 28]).unwrap();
        store.store_packed_prekeys(packed, false).await.unwrap();
        store.store_signed_prekey(1, b"PLAIN-signed").await.unwrap();
        store.put_sender_key("g", b"PLAIN-sender").await.unwrap();
        store
            .put_sender_keys_batch(&[("h".into(), b(b"PLAIN-sender-batch"))])
            .await
            .unwrap();
        let sync = AppStateSyncKey {
            key_data: SYNC_KEY.to_vec(),
            fingerprint: vec![1],
            timestamp: 7,
        };
        store.set_sync_key(b"id", sync).await.unwrap();
    }

    #[tokio::test]
    async fn keys_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let before = {
            let store = EncryptedStore::open(&path).await.unwrap();
            assert!(!store.exists().await.unwrap());
            store.create().await.unwrap();
            store_everything(&store).await;
            store.load().await.unwrap().unwrap()
        };

        let store = EncryptedStore::open(&path).await.unwrap();

        assert!(store.exists().await.unwrap());
        let after = store.load().await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&after).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        assert_eq!(after.device_props, before.device_props);
        assert_eq!(
            store.get_session("a").await.unwrap().unwrap(),
            "PLAIN-session"
        );
        let batch = store.get_sessions_batch(&["b".into()]).await.unwrap();
        assert_eq!(batch[0].1, "PLAIN-session-batch");
        assert_eq!(store.load_prekey(1).await.unwrap().unwrap(), "PLAIN-prekey");
        assert_eq!(
            store.load_prekey(2).await.unwrap().unwrap(),
            "PLAIN-prekey-batch"
        );
        let mut packed = store.load_prekeys_batch(&[3, 4]).await.unwrap();
        packed.sort();
        assert_eq!(
            packed,
            vec![(3, "PLAIN-packed-1".into()), (4, "PLAIN-packed-2".into())]
        );
        assert_eq!(
            store.load_signed_prekey(1).await.unwrap().unwrap(),
            b"PLAIN-signed"
        );
        assert_eq!(
            store.load_all_signed_prekeys().await.unwrap(),
            vec![(1, b"PLAIN-signed".to_vec())]
        );
        assert_eq!(
            store.get_sender_key("g").await.unwrap().unwrap(),
            b"PLAIN-sender"
        );
        assert_eq!(
            store.get_sender_key("h").await.unwrap().unwrap(),
            b"PLAIN-sender-batch"
        );
        let sync = store.get_sync_key(b"id").await.unwrap().unwrap();
        assert_eq!(
            (&sync.key_data[..], &sync.fingerprint[..], sync.timestamp),
            (&SYNC_KEY[..], &[1][..], 7)
        );
    }

    #[tokio::test]
    async fn no_key_reaches_the_disk_unencrypted() {
        let dir = tempfile::tempdir().unwrap();
        let store = EncryptedStore::open(&dir.path().join("t.db"))
            .await
            .unwrap();
        store.create().await.unwrap();
        store_everything(&store).await;
        let device = store.load().await.unwrap().unwrap();

        let disk = files(dir.path());

        assert!(
            contains(&disk, b"CREATE TABLE"),
            "must be reading the real files"
        );
        assert!(!contains(&disk, b"PLAIN-"));
        assert!(!contains(&disk, &device.adv_secret_key));
        for pair in [
            &device.noise_key,
            &device.identity_key,
            &device.signed_pre_key,
        ] {
            assert!(!contains(&disk, &pair.private_key.serialize()[..]));
        }
    }

    #[tokio::test]
    async fn clearing_forgets_the_account_and_allows_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = EncryptedStore::open(&dir.path().join("t.db"))
            .await
            .unwrap();
        store.create().await.unwrap();
        store_everything(&store).await;
        let old = store.load().await.unwrap().unwrap();

        store.clear().await.unwrap();

        assert!(!store.exists().await.unwrap());
        assert!(store.load().await.unwrap().is_none());
        assert!(store.get_session("a").await.unwrap().is_none());
        store.create().await.unwrap();
        assert_ne!(
            store.load().await.unwrap().unwrap().adv_secret_key,
            old.adv_secret_key
        );
    }

    /// The trait's defaults for these drop the data.
    #[tokio::test]
    async fn optional_storage_is_forwarded() {
        let dir = tempfile::tempdir().unwrap();
        let store = EncryptedStore::open(&dir.path().join("t.db"))
            .await
            .unwrap();
        store.create().await.unwrap();

        store
            .store_pending_inbound("c", "s", "1", b"waiting")
            .await
            .unwrap();
        store.put_group_metadata("g@g.us", b"meta").await.unwrap();

        assert_eq!(
            store
                .get_pending_inbound("c", "s", "1")
                .await
                .unwrap()
                .unwrap(),
            b"waiting"
        );
        assert_eq!(
            store.get_group_metadata("g@g.us").await.unwrap().unwrap(),
            b"meta"
        );
        assert_eq!(
            store.supports_pending_insert_batch(),
            store.inner.supports_pending_insert_batch()
        );
    }
}
