use freight_domain::cargo::{CargoForm, PackagingKind};
use freight_domain::error::DomainError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PhysicsError {
    #[error(transparent)]
    Domain(#[from] DomainError),

    #[error("cart cannot be empty")]
    EmptyCart,

    #[error("weight calculation overflowed for cart line {line_id}")]
    WeightOverflow { line_id: u32 },

    #[error(
        "cart line {line_id} has unsafe packaging ({packaging:?}) for cargo form ({form:?})"
    )]
    IncompatiblePackaging {
        line_id: u32,
        form: CargoForm,
        packaging: PackagingKind,
    },

    #[error(
        "fragile cart line {line_id} ({gross_lbs} lbs) exceeds single-truck limit ({max_lbs} lbs) and must be split by quantity"
    )]
    SingleFragileLineExceedsLimit {
        line_id: u32,
        gross_lbs: u32,
        max_lbs: u32,
    },
}