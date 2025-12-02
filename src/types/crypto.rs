use serde::{Serialize, Deserialize};

/// PublicKey represents a cryptographic public key used for signature verification
/// and leader identification in the Bitcoin-NG consensus protocol.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// Create a PublicKey from a byte array
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        PublicKey(bytes)
    }

    /// Create a PublicKey from a Vec<u8>
    /// Returns None if the vector is not exactly 32 bytes
    pub fn from_vec(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() != 32 {
            None
        } else {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            Some(PublicKey(arr))
        }
    }

    /// Create a PublicKey from a byte slice
    /// Returns None if the slice is not exactly 32 bytes
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 32 {
            None
        } else {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(bytes);
            Some(PublicKey(arr))
        }
    }

    /// Get the bytes of the public key as a slice
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Get the length of the public key in bytes
    pub fn len(&self) -> usize {
        32
    }

    /// Check if the public key is empty (always false for fixed-size key)
    pub fn is_empty(&self) -> bool {
        false
    }
}

impl AsRef<[u8]> for PublicKey {
    fn as_ref(&self) -> &[u8] {
        &self.0[..]
    }
}
