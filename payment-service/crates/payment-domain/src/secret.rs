use std::fmt::{Debug, Formatter, Result as FmtResult};

#[derive(Clone)]
pub struct RedactedSecret(String);

impl RedactedSecret {
    #[must_use]
    pub fn new(raw: String) -> Self {
        Self(raw)
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Debug for RedactedSecret {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.write_str("RedactedSecret([REDACTED])")
    }
}