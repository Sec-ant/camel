//! Glossary vocabulary shared by layout checks and rendered output.

use crate::{error::Error, host::Host, store::read_optional_json};
use std::collections::BTreeMap;

/// The glossary translations, which the typesetter keeps unbroken.
pub(super) async fn word_break_hints(host: &impl Host) -> Result<Vec<String>, Error> {
    Ok(
        read_optional_json::<BTreeMap<String, String>>(host, "glossary.json")
            .await?
            .map(|glossary| glossary.into_values().collect())
            .unwrap_or_default(),
    )
}
