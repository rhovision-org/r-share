//! The deployment manifest written by `harness/install.py`.
//!
//! Only `root_uri` is required. The component map is advisory: the Root is the authority,
//! and a client must resolve keys through it rather than trust a copied URI.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Result, RshareError};
use crate::RegistryUri;

/// A reviewed network identity, supplied independently of a node's advertised identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainIdentityPin {
    pub network_id: String,
    pub shard_id: String,
    pub genesis_block_hash: String,
}

impl ChainIdentityPin {
    pub fn validate(&self) -> Result<()> {
        if self.network_id.trim().is_empty()
            || self.network_id.trim() != self.network_id
            || self.shard_id.trim().is_empty()
            || self.shard_id.trim() != self.shard_id
            || self.genesis_block_hash.len() != 64
            || !self
                .genesis_block_hash
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(RshareError::Manifest(
                "chain_identity requires networkId, shardId and a 64-hex genesisBlockHash".into(),
            ));
        }
        Ok(())
    }
}

/// A deployment manifest. `components` maps a deploy file to the URIs it registered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub root_uri: RegistryUri,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_identity: Option<ChainIdentityPin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, Vec<Vec<String>>>,
}

impl Manifest {
    /// Parse a manifest document and validate the root URI.
    pub fn from_json(document: &str) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(document)
            .map_err(|error| RshareError::Manifest(error.to_string()))?;
        let root = value
            .get("root_uri")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| RshareError::Manifest("missing root_uri".into()))?;
        let root_uri = RegistryUri::new(root)?;
        let components = value
            .get("components")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| RshareError::Manifest(format!("components: {error}")))?
            .unwrap_or_default();
        let chain_identity: Option<ChainIdentityPin> = value
            .get("chain_identity")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| RshareError::Manifest(format!("chain_identity: {error}")))?;
        if let Some(pin) = &chain_identity {
            pin.validate()?;
        }
        Ok(Self {
            root_uri,
            chain_identity,
            components,
        })
    }

    /// Serialize the manifest back to JSON.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(self).map_err(RshareError::from)
    }

    /// The Root URI.
    pub fn root_uri(&self) -> &RegistryUri {
        &self.root_uri
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_installer_shape() {
        let manifest = Manifest::from_json(
            r#"{"root_uri":"rho:id:abc123","components":{"00_root.rho":[["rho:id:abc123"]]}}"#,
        )
        .unwrap();
        assert_eq!(manifest.root_uri.as_str(), "rho:id:abc123");
        assert_eq!(manifest.components.len(), 1);
    }

    #[test]
    fn components_are_optional() {
        let manifest = Manifest::from_json(r#"{"root_uri":"rho:id:abc123"}"#).unwrap();
        assert!(manifest.components.is_empty());
    }

    #[test]
    fn reviewed_identity_round_trips_and_invalid_pins_fail() {
        let value = serde_json::json!({
            "root_uri": "rho:id:abc123",
            "chain_identity": {
                "networkId": "fixture",
                "shardId": "/fixture",
                "genesisBlockHash": "ab".repeat(32)
            }
        });
        let manifest = Manifest::from_json(&value.to_string()).unwrap();
        assert_eq!(
            Manifest::from_json(&manifest.to_json().unwrap()).unwrap(),
            manifest
        );
        for (field, invalid) in [
            ("networkId", serde_json::json!("")),
            ("shardId", serde_json::json!(" ")),
            ("genesisBlockHash", serde_json::json!("not-a-hash")),
            ("genesisBlockHash", serde_json::json!(null)),
        ] {
            let mut malformed = value.clone();
            malformed["chain_identity"][field] = invalid;
            assert!(Manifest::from_json(&malformed.to_string()).is_err());
        }
    }

    #[test]
    fn refuses_a_non_registry_root() {
        assert!(Manifest::from_json(r#"{"root_uri":"http://example.com"}"#).is_err());
    }
}
