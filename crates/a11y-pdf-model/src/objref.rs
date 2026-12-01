//! Indirect object references and shared value types.

use std::fmt;

use hayro_syntax::object::{ObjRef as HayroRef, ObjectIdentifier};

/// Indirect object reference (`num gen R`), used as evidence in diagnostics and findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef {
    /// Object number.
    pub num: u32,
    /// Generation number.
    pub generation: u16,
}

impl ObjRef {
    /// Creates a reference.
    pub fn new(num: u32, generation: u16) -> Self {
        Self { num, generation }
    }

    pub(crate) fn to_hayro(self) -> ObjectIdentifier {
        ObjectIdentifier::new(self.num, i32::from(self.generation))
    }
}

impl fmt::Display for ObjRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.num, self.generation)
    }
}

fn clamp_generation(generation: i32) -> u16 {
    u16::try_from(generation).unwrap_or(u16::MAX)
}

impl From<ObjectIdentifier> for ObjRef {
    fn from(id: ObjectIdentifier) -> Self {
        Self::new(id.obj_number, clamp_generation(id.gen_number))
    }
}

impl From<HayroRef> for ObjRef {
    fn from(r: HayroRef) -> Self {
        Self::new(r.obj_number, clamp_generation(r.gen_number))
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for ObjRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Severity of a diagnostic or a failed rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize),
    serde(rename_all = "lowercase")
)]
pub enum Severity {
    /// Informational note.
    Info,
    /// Problem that does not necessarily break conformance.
    Warning,
    /// Conformance failure or damaged file.
    Error,
}
