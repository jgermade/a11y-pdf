//! Free fonts bundled with the a11y-pdf renderer, chosen with Cargo features.
//!
//! - `noto` (default): Noto Serif, Noto Sans and Noto Sans Mono, under the SIL Open Font
//!   License 1.1 (`fonts/noto/OFL.txt`).
//! - `dejavu`: DejaVu Serif, DejaVu Sans and DejaVu Sans Mono 2.37, under the Bitstream
//!   Vera license with public-domain changes (`fonts/dejavu/LICENSE`).
//!
//! The renderer maps the generic families (`serif`, `sans-serif`, `monospace`) to the
//! first enabled family in that order and uses the others as fallbacks. With no feature
//! enabled, the host must supply every font (the usual setup for WebAssembly pages that
//! load their own fonts).

/// A CSS generic font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Generic {
    /// `serif`.
    Serif,
    /// `sans-serif`.
    SansSerif,
    /// `monospace`.
    Monospace,
}

/// A font file bundled in this crate.
#[derive(Debug, Clone, Copy)]
pub struct BundledFont {
    /// The family name in the font's naming table.
    pub family: &'static str,
    /// The generic family it serves.
    pub generic: Generic,
    /// The font file (TrueType).
    pub data: &'static [u8],
}

#[cfg(any(feature = "noto", feature = "dejavu"))]
macro_rules! fonts {
    ($dir:literal, $family:literal, $generic:expr, [$($file:literal),+]) => {
        [$(BundledFont {
            family: $family,
            generic: $generic,
            data: include_bytes!(concat!("../fonts/", $dir, "/", $file)),
        }),+]
    };
}

#[cfg(feature = "noto")]
const NOTO: &[BundledFont] = &{
    let serif = fonts!(
        "noto",
        "Noto Serif",
        Generic::Serif,
        [
            "NotoSerif-Regular.ttf",
            "NotoSerif-Bold.ttf",
            "NotoSerif-Italic.ttf",
            "NotoSerif-BoldItalic.ttf"
        ]
    );
    let sans = fonts!(
        "noto",
        "Noto Sans",
        Generic::SansSerif,
        [
            "NotoSans-Regular.ttf",
            "NotoSans-Bold.ttf",
            "NotoSans-Italic.ttf",
            "NotoSans-BoldItalic.ttf"
        ]
    );
    let mono = fonts!(
        "noto",
        "Noto Sans Mono",
        Generic::Monospace,
        ["NotoSansMono-Regular.ttf", "NotoSansMono-Bold.ttf"]
    );
    [
        serif[0], serif[1], serif[2], serif[3], sans[0], sans[1], sans[2], sans[3], mono[0],
        mono[1],
    ]
};

#[cfg(feature = "dejavu")]
const DEJAVU: &[BundledFont] = &{
    let serif = fonts!(
        "dejavu",
        "DejaVu Serif",
        Generic::Serif,
        [
            "DejaVuSerif.ttf",
            "DejaVuSerif-Bold.ttf",
            "DejaVuSerif-Italic.ttf",
            "DejaVuSerif-BoldItalic.ttf"
        ]
    );
    let sans = fonts!(
        "dejavu",
        "DejaVu Sans",
        Generic::SansSerif,
        [
            "DejaVuSans.ttf",
            "DejaVuSans-Bold.ttf",
            "DejaVuSans-Oblique.ttf",
            "DejaVuSans-BoldOblique.ttf"
        ]
    );
    let mono = fonts!(
        "dejavu",
        "DejaVu Sans Mono",
        Generic::Monospace,
        ["DejaVuSansMono.ttf", "DejaVuSansMono-Bold.ttf"]
    );
    [
        serif[0], serif[1], serif[2], serif[3], sans[0], sans[1], sans[2], sans[3], mono[0],
        mono[1],
    ]
};

/// Every bundled font enabled by the crate features, Noto first.
pub fn bundled() -> Vec<BundledFont> {
    #[allow(unused_mut)]
    let mut out = Vec::new();
    #[cfg(feature = "noto")]
    out.extend_from_slice(NOTO);
    #[cfg(feature = "dejavu")]
    out.extend_from_slice(DEJAVU);
    out
}

/// The bundled families for a generic family, in preference order.
pub fn families_for(generic: Generic) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for f in bundled() {
        if f.generic == generic && !out.contains(&f.family) {
            out.push(f.family);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_are_truetype() {
        for f in bundled() {
            assert_eq!(&f.data[..4], &[0, 1, 0, 0], "{}", f.family);
        }
    }

    #[cfg(all(feature = "noto", not(feature = "dejavu")))]
    #[test]
    fn noto_by_default() {
        assert_eq!(bundled().len(), 10);
        assert_eq!(families_for(Generic::Serif), ["Noto Serif"]);
        assert_eq!(families_for(Generic::Monospace), ["Noto Sans Mono"]);
    }

    #[cfg(all(feature = "noto", feature = "dejavu"))]
    #[test]
    fn dejavu_falls_back_after_noto() {
        assert_eq!(
            families_for(Generic::SansSerif),
            ["Noto Sans", "DejaVu Sans"]
        );
    }
}
