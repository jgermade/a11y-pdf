//! Diagnostics produced while reading a PDF.

use crate::objref::{ObjRef, Severity};

/// What a diagnostic is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DiagnosticCode {
    /// No `%PDF-x.y` header in the first 1024 bytes.
    HeaderMissing,
    /// The header exists but does not start at byte 0.
    HeaderOffset,
    /// No `%%EOF` marker near the end of the file.
    EofMissing,
    /// No `startxref` keyword.
    StartxrefMissing,
    /// `startxref` does not point at a cross-reference section.
    StartxrefInvalid,
    /// A cross-reference section or its `/Prev` chain is malformed.
    XrefInvalid,
    /// A cross-reference entry does not point at its `N G obj` header.
    XrefOffset,
    /// A stream's `/Length` does not match the position of `endstream`.
    StreamLength,
    /// The structure tree contains a cycle.
    StructCycle,
    /// A structure element or kid is malformed.
    StructInvalid,
    /// The role map contains a cycle.
    RoleMapCycle,
    /// The parent tree is malformed.
    ParentTreeInvalid,
    /// Marked content could not be attributed to its content streams.
    ContentStreamUnresolved,
    /// Glyph runs could not be attributed to a font dictionary.
    FontUnresolved,
    /// A safety limit (depth or size) was reached while reading.
    LimitReached,
}

impl DiagnosticCode {
    /// Stable identifier, for example `syntax.xref-offset`.
    pub fn id(self) -> &'static str {
        match self {
            Self::HeaderMissing => "syntax.header-missing",
            Self::HeaderOffset => "syntax.header-offset",
            Self::EofMissing => "syntax.eof-missing",
            Self::StartxrefMissing => "syntax.startxref-missing",
            Self::StartxrefInvalid => "syntax.startxref-invalid",
            Self::XrefInvalid => "syntax.xref-invalid",
            Self::XrefOffset => "syntax.xref-offset",
            Self::StreamLength => "syntax.stream-length",
            Self::StructCycle => "struct.cycle",
            Self::StructInvalid => "struct.invalid",
            Self::RoleMapCycle => "struct.rolemap-cycle",
            Self::ParentTreeInvalid => "struct.parent-tree-invalid",
            Self::ContentStreamUnresolved => "content.stream-unresolved",
            Self::FontUnresolved => "content.font-unresolved",
            Self::LimitReached => "model.limit-reached",
        }
    }

    /// Default severity of the code.
    pub fn severity(self) -> Severity {
        match self {
            Self::HeaderOffset
            | Self::EofMissing
            | Self::LimitReached
            | Self::ContentStreamUnresolved
            | Self::FontUnresolved => Severity::Warning,
            _ => Severity::Error,
        }
    }
}

/// A problem found while reading the file, with its location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// What the diagnostic is about.
    pub code: DiagnosticCode,
    /// Human-readable explanation.
    pub message: String,
    /// Byte offset in the file, if relevant.
    pub offset: Option<usize>,
    /// Object concerned, if any.
    pub object: Option<ObjRef>,
}

impl Diagnostic {
    pub(crate) fn new(code: DiagnosticCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            offset: None,
            object: None,
        }
    }

    pub(crate) fn at(mut self, offset: usize) -> Self {
        self.offset = Some(offset);
        self
    }

    pub(crate) fn object(mut self, object: ObjRef) -> Self {
        self.object = Some(object);
        self
    }
}
