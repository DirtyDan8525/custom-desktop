use serde::de::DeserializeOwned;

use crate::fetch::FetchError;

pub fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T, FetchError> {
    serde_json::from_slice(body).map_err(|error| FetchError::Bad(format!("unexpected answer: {error}")))
}
