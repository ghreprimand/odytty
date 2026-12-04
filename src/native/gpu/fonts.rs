// SPDX-License-Identifier: GPL-3.0-only
//! Style-face resolution and symbol/Nerd-font fallback helpers for the GPU
//! renderer: the four-face [`StyleFonts`] set, the symbol chain and
//! per-codepoint symbol-map overrides, and the one-inventory startup
//! coordinator.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::text::FontHandle;

use crate::emoji::EmojiRasterizer;
use crate::ligature::LigatureFonts;
use crate::native::options::{NativeError, NativeOptions};
use crate::text::{self, FontStyle};

/// Most weight faces tried before the regular face is used.
const MAX_WEIGHT_FACE_CANDIDATES: usize = 8;

#[derive(Debug, Clone)]
pub(in crate::native) struct StyleFonts {
    regular: Arc<FontHandle>,
    bold: Arc<FontHandle>,
    italic: Arc<FontHandle>,
    bold_italic: Arc<FontHandle>,
}

impl StyleFonts {
    pub(in crate::native) fn regular(font: FontHandle) -> Self {
        let font = Arc::new(font);
        Self {
            regular: font.clone(),
            bold: font.clone(),
            italic: font.clone(),
            bold_italic: font,
        }
    }

    pub(super) fn load(options: &NativeOptions) -> Result<Self, NativeError> {
        Self::load_from(
            options.font_path.as_deref(),
            options.font_path_explicit,
            &options.font_family,
            &options.font_weight,
        )
    }

    /// Resolve the four style faces for the configured family and optional
    /// weight. An empty `font_weight` loads the regular face through
    /// [`text::load_font_with_path`]; otherwise the weight face is chosen within
    /// the family by [`text::resolve_font_weight_face`]. A missing weight face
    /// warns and falls back to the regular face (real faces only, never
    /// synthetic weight). Bold and italic always come from the plain
    /// `font_family`, so SGR bold stays distinct from the base weight.
    ///
    /// An explicit `font` file (`font_path_explicit`) always wins: it supplies
    /// every style slot, and neither the weight nor the family is searched, so
    /// a host-installed copy of the configured family never mixes in.
    pub(super) fn load_from(
        font_path: Option<&Path>,
        font_path_explicit: bool,
        font_family: &str,
        font_weight: &str,
    ) -> Result<Self, NativeError> {
        Self::load_from_dirs(
            font_path,
            font_path_explicit,
            font_family,
            font_weight,
            &text::font_search_dirs(),
        )
    }

    /// [`Self::load_from`] over explicit font roots, so tests stay hermetic.
    fn load_from_dirs(
        font_path: Option<&Path>,
        font_path_explicit: bool,
        font_family: &str,
        font_weight: &str,
        dirs: &[PathBuf],
    ) -> Result<Self, NativeError> {
        if font_path.is_none() && text::is_bundled_font_family(font_family) {
            return Self::load_bundled(font_family, font_weight);
        }
        if let Some(path) = font_path.filter(|_| font_path_explicit) {
            let regular = text::load_font_with_path(Some(path))
                .map_err(|err| NativeError::Text(err.to_string()))?;
            return Ok(Self::regular(regular));
        }

        let regular = if font_weight.trim().is_empty() {
            text::load_font_with_path(font_path)
                .map_err(|err| NativeError::Text(err.to_string()))?
        } else {
            let family = font_family.trim();
            let weight = font_weight.trim();
            let candidates = text::resolve_font_weight_faces(family, weight, dirs);
            // A best match that fails to load falls through to the next
            // candidate (bounded) before the regular face is used.
            let loaded = candidates
                .iter()
                .take(MAX_WEIGHT_FACE_CANDIDATES)
                .find_map(|path| match text::load_font_at(path) {
                    Ok(font) => Some(font),
                    Err(err) => {
                        tracing::warn!("font_weight: {err}; trying the next {weight:?} face");
                        None
                    }
                });
            match loaded {
                Some(font) => font,
                None => {
                    if candidates.is_empty() {
                        tracing::warn!(
                            "font_weight: no {weight:?} face found for family {family:?}; using the regular face"
                        );
                    } else {
                        tracing::warn!(
                            "font_weight: no {weight:?} face for family {family:?} loaded; using the regular face"
                        );
                    }
                    text::load_font_with_path(font_path)
                        .map_err(|err| NativeError::Text(err.to_string()))?
                }
            }
        };
        let mut fonts = Self::regular(regular);

        // BOLD INVARIANT: bold/italic discovery always uses the PLAIN family so
        // SGR bold contrasts with the chosen base weight (never "Light Bold").
        if let Some(matched) = text::resolve_font_family(font_family, dirs) {
            if let Some(font) = matched.bold.as_deref().and_then(load_optional_style_font) {
                fonts.bold = Arc::new(font);
            }
            if let Some(font) = matched.italic.as_deref().and_then(load_optional_style_font) {
                fonts.italic = Arc::new(font);
            }
            if let Some(font) = matched
                .bold_italic
                .as_deref()
                .and_then(load_optional_style_font)
            {
                fonts.bold_italic = Arc::new(font);
            }
        }

        Ok(fonts)
    }

    fn load_bundled(font_family: &str, font_weight: &str) -> Result<Self, NativeError> {
        // Resolve the concrete bundled family (Victor Mono default, JetBrains
        // Mono selectable, "monospace"/empty → default). All weight/style faces
        // are then drawn from that one family.
        let family = text::bundled_family_for(font_family);
        let regular = if font_weight.trim().is_empty() {
            text::load_bundled_style_for(family, FontStyle::Regular)
        } else {
            match text::load_bundled_weight_for(family, font_weight.trim(), false) {
                Some(font) => Ok(font),
                None => {
                    tracing::warn!(
                        "font_weight: bundled {family} has no {:?} weight face; using the regular face",
                        font_weight.trim()
                    );
                    text::load_bundled_style_for(family, FontStyle::Regular)
                }
            }
        }
        .map_err(|err| NativeError::Text(err.to_string()))?;

        let regular = Arc::new(regular);
        let bold = Arc::new(
            text::load_bundled_style_for(family, FontStyle::Bold)
                .map_err(|err| NativeError::Text(err.to_string()))?,
        );
        let italic = Arc::new(
            text::load_bundled_style_for(family, FontStyle::Italic)
                .map_err(|err| NativeError::Text(err.to_string()))?,
        );
        let bold_italic = Arc::new(
            text::load_bundled_style_for(family, FontStyle::BoldItalic)
                .map_err(|err| NativeError::Text(err.to_string()))?,
        );

        Ok(Self {
            regular,
            bold,
            italic,
            bold_italic,
        })
    }

    pub(in crate::native) fn font_for(&self, style: FontStyle) -> &FontHandle {
        match style {
            FontStyle::Regular => &self.regular,
            FontStyle::Bold => &self.bold,
            FontStyle::Italic => &self.italic,
            FontStyle::BoldItalic => &self.bold_italic,
        }
    }

    /// Which styles have **no real face** loaded and must be synthesized from the
    /// Regular outline. Returns `(bold, italic, bold_italic)`, each `true` when
    /// that style slot is still the very same `Arc` as Regular - which is exactly
    /// the state [`StyleFonts::regular`] leaves a slot in until `load_from`
    /// replaces it with a real face from disk. Drives
    /// [`GlyphAtlas::set_synthetic_styles`].
    pub(in crate::native) fn synthetic_mask(&self) -> (bool, bool, bool) {
        (
            Arc::ptr_eq(&self.regular, &self.bold),
            Arc::ptr_eq(&self.regular, &self.italic),
            Arc::ptr_eq(&self.regular, &self.bold_italic),
        )
    }

    pub(super) fn regular_font(&self) -> &FontHandle {
        &self.regular
    }

    /// The same four faces with the alternate-zero control applied or
    /// cleared on each (see [`FontHandle::with_zero_feature`]). A style slot
    /// that shares the Regular face keeps sharing the new Regular face, so
    /// [`Self::synthetic_mask`] is unchanged by the toggle.
    pub(in crate::native) fn with_zero_feature(&self, enabled: bool) -> Self {
        let apply = |face: &Arc<FontHandle>| Arc::new((**face).clone().with_zero_feature(enabled));
        let regular = apply(&self.regular);
        let share_or_apply = |face: &Arc<FontHandle>| {
            if Arc::ptr_eq(face, &self.regular) {
                Arc::clone(&regular)
            } else {
                apply(face)
            }
        };
        Self {
            bold: share_or_apply(&self.bold),
            italic: share_or_apply(&self.italic),
            bold_italic: share_or_apply(&self.bold_italic),
            regular,
        }
    }
}

impl LigatureFonts for StyleFonts {
    fn ligature_font(&self, style: FontStyle) -> &FontHandle {
        self.font_for(style)
    }
}

fn load_optional_style_font(path: &std::path::Path) -> Option<FontHandle> {
    text::load_font_at(path).ok()
}

/// Effective RV6 symbol / Nerd-font fallback switch. The legacy env var remains
/// an override for native smoke setups; otherwise the first-class setting drives
/// the renderer.
pub(super) fn effective_symbol_fallback_enabled() -> bool {
    env_flag_override(crate::settings::SYMBOL_FALLBACK_ENV)
        .unwrap_or_else(crate::settings::symbol_fallback_enabled)
}

/// Effective explicit symbol font path. The legacy env path wins when present;
/// otherwise the first-class setting may name a font file. `None` means
/// auto-discover a suitable symbol face.
pub(super) fn effective_symbol_font_path() -> Option<PathBuf> {
    std::env::var_os(crate::settings::SYMBOL_FONT_ENV)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(crate::settings::symbol_font_path)
}

/// Resolve the ordered symbol / Nerd-font fallback **chain** when enabled, else
/// an empty `Vec`. A missing chain with the switch on is not fatal -- the
/// renderer keeps the hollow-box behavior.
///
/// Chain order is **explicit > bundled (v3, then v2) > host**, owned by
/// [`text::resolve_symbol_fonts_with_source`] so the renderer and `--show-config`
/// agree on which faces are in play. The bundled faces are the reliable default,
/// so the out-of-the-box icon path does not depend on host-installed Nerd fonts;
/// the atlas walks the chain per glyph, so coverage is the union of all faces.
pub(super) fn resolve_symbol_fallback(
    enabled: bool,
    explicit_path: Option<&Path>,
) -> Vec<Arc<FontHandle>> {
    let inventory = text::FontFileInventory::new(text::font_search_dirs());
    resolve_symbol_fallback_with_inventory(enabled, explicit_path, &inventory)
}

pub(super) fn resolve_symbol_fallback_with_inventory(
    enabled: bool,
    explicit_path: Option<&Path>,
    inventory: &text::FontFileInventory,
) -> Vec<Arc<FontHandle>> {
    if !enabled {
        return Vec::new();
    }
    text::resolve_symbol_fonts_with_inventory(explicit_path, inventory)
        .1
        .into_iter()
        .map(Arc::new)
        .collect()
}

/// Host-font resources resolved together during native startup.
///
/// Keeping this coordinator outside GPU construction makes the one-inventory
/// contract hermetic to test: symbol discovery and emoji fallback receive the
/// same startup-local inventory, while live settings reload continues to use
/// [`resolve_symbol_fallback`] and therefore observes a fresh host scan.
pub(super) struct StartupFonts {
    pub(super) symbol_fallback: Vec<Arc<FontHandle>>,
    pub(super) emoji_rasterizer: EmojiRasterizer,
    #[cfg(test)]
    inventory_collections: usize,
}

pub(super) fn resolve_startup_fonts(
    symbol_fallback_enabled: bool,
    explicit_path: Option<&Path>,
) -> StartupFonts {
    resolve_startup_fonts_with(
        symbol_fallback_enabled,
        explicit_path,
        || text::FontFileInventory::new(text::font_search_dirs()),
        EmojiRasterizer::discover_with_inventory,
    )
}

fn resolve_startup_fonts_with(
    symbol_fallback_enabled: bool,
    explicit_path: Option<&Path>,
    inventory_factory: impl FnOnce() -> text::FontFileInventory,
    discover_emoji: impl FnOnce(&text::FontFileInventory) -> EmojiRasterizer,
) -> StartupFonts {
    // `FnOnce` makes this the sole inventory construction point in the
    // coordinator. Both consumers below must borrow this exact value.
    let inventory = inventory_factory();
    let symbol_fallback =
        resolve_symbol_fallback_with_inventory(symbol_fallback_enabled, explicit_path, &inventory);
    let emoji_rasterizer = discover_emoji(&inventory);
    StartupFonts {
        symbol_fallback,
        emoji_rasterizer,
        #[cfg(test)]
        inventory_collections: inventory.collection_count(),
    }
}

/// Install the runtime per-codepoint glyph fallback resolver on `atlas`, or
/// clear it. On Linux/Unix (non-macOS) the resolver is a `fc-match :charset`
/// query; on Windows and macOS it is the stock script-face lookup in
/// `text::script_fallback`. Both ([`text::runtime_resolve_symbol_font`]) are
/// consulted only after the static chain (bundled faces and the platform symbol
/// tail) misses, and the atlas caches each codepoint, so the lookup runs at most
/// once per distinct missing codepoint. It is installed only when symbol
/// fallback is `enabled`, so disabling the feature leaves both the static chain
/// and the runtime query off.
pub(super) fn install_runtime_symbol_resolver(atlas: &mut text::GlyphAtlas, enabled: bool) {
    let resolver =
        enabled.then_some(text::runtime_resolve_symbol_font as crate::atlas::RuntimeSymbolResolver);
    atlas.set_runtime_symbol_resolver(resolver);
}

/// Resolve a SYMMAP override map's font-family names to loaded faces (SYMMAP).
///
/// Each rule's family name is resolved against the host font search dirs; on
/// success the regular face is loaded and paired with the rule's inclusive
/// codepoint range. A family that does not resolve (missing, or not a monospace
/// face) is **skipped with a warning** - the range falls through to normal font
/// resolution rather than crashing, mirroring the resilient `symbol_fallback`
/// path. An empty map resolves to an empty `Vec` (the identity / off path).
pub(super) fn resolve_symbol_map_fonts(
    map: &crate::text::SymbolMap,
) -> Vec<(u32, u32, Arc<FontHandle>)> {
    if map.is_empty() {
        return Vec::new();
    }
    let dirs = text::font_search_dirs();
    let mut result = Vec::with_capacity(map.len());
    for rule in map.rules() {
        let (start, end) = rule.bounds();
        match text::resolve_font_family(rule.font(), &dirs) {
            Some(matched) => match text::load_font_at(&matched.regular) {
                Ok(font) => result.push((start, end, Arc::new(font))),
                Err(err) => tracing::warn!(
                    "symbol_map: {err}; skipping override for U+{start:04X}-U+{end:04X}"
                ),
            },
            None => tracing::warn!(
                "symbol_map: font family {:?} not found (or not monospace); skipping override for U+{start:04X}-U+{end:04X}",
                rule.font()
            ),
        }
    }
    result
}

fn env_flag_override(name: &str) -> Option<bool> {
    std::env::var(name).ok().map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh font fixture directory, removed when the guard drops, so a
    /// failed assertion does not leave it in the shared temp directory.
    struct FixtureDir(PathBuf);

    impl std::ops::Deref for FixtureDir {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }

    impl Drop for FixtureDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn startup_fixture_dir() -> FixtureDir {
        FixtureDir(crate::test_dirs::fresh_temp_dir("osf"))
    }

    fn bundled_regular_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf")
    }

    #[test]
    fn weight_face_falls_through_an_unloadable_best_match() {
        // "Bold" ranks TestMono-Bold first (shorter stem) and TestMono-SemiBold
        // second. The best match is not a font; the second loads.
        let dir = startup_fixture_dir();
        std::fs::write(dir.join("TestMono-Bold.ttf"), b"not a font").expect("write broken face");
        let semibold = dir.join("TestMono-SemiBold.ttf");
        std::fs::copy(bundled_regular_path(), &semibold).expect("copy loadable face");
        let ranked =
            text::resolve_font_weight_faces("TestMono", "Bold", std::slice::from_ref(&*dir));
        assert_eq!(ranked, [dir.join("TestMono-Bold.ttf"), semibold.clone()]);
        let fonts = StyleFonts::load_from_dirs(
            None,
            false,
            "TestMono",
            "Bold",
            std::slice::from_ref(&*dir),
        )
        .expect("fonts load");
        let expected = std::fs::read(&semibold).expect("read loadable face");
        assert_eq!(
            fonts.regular.as_slice(),
            expected.as_slice(),
            "the next weight candidate is used, not the regular fallback"
        );
    }

    #[test]
    fn the_reported_family_is_the_loaded_face_not_the_requested_one() {
        // An explicit file wins over the configured family name.
        let explicit = StyleFonts::load_from_dirs(
            Some(&bundled_regular_path()),
            true,
            "Requested But Not Loaded",
            "",
            &[],
        )
        .expect("explicit file loads");
        assert_eq!(
            explicit.regular_font().family_name().as_deref(),
            Some("JetBrains Mono")
        );
        // An unresolvable family falls back to the bundled face, and that face
        // is what is reported.
        let fallback = StyleFonts::load_from_dirs(None, false, "No Such Family", "", &[])
            .expect("fallback loads");
        assert_eq!(
            fallback.regular_font().family_name().as_deref(),
            Some(text::BUNDLED_FONT_FAMILY)
        );
    }

    #[test]
    fn an_explicit_font_file_supplies_every_style_without_family_discovery() {
        // The configured family is installed with Regular and Bold faces, and
        // a weight is set; an explicit file must still be the only face used.
        let dir = startup_fixture_dir();
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/jetbrains-mono");
        for face in [
            "JetBrainsMono-Regular.ttf",
            "JetBrainsMono-Bold.ttf",
            "JetBrainsMono-Italic.ttf",
        ] {
            std::fs::copy(assets.join(face), dir.join(face)).expect("copy family face");
        }
        let explicit = assets.join("JetBrainsMono-Light.ttf");
        let expected = std::fs::read(&explicit).expect("read explicit face");
        for weight in ["", "Bold"] {
            let fonts = StyleFonts::load_from_dirs(
                Some(&explicit),
                true,
                text::JETBRAINS_FONT_FAMILY,
                weight,
                std::slice::from_ref(&*dir),
            )
            .expect("fonts load");
            assert_eq!(fonts.regular.as_slice(), expected.as_slice(), "{weight:?}");
            for (style, face) in [
                ("bold", &fonts.bold),
                ("italic", &fonts.italic),
                ("bold italic", &fonts.bold_italic),
            ] {
                assert!(
                    Arc::ptr_eq(&fonts.regular, face),
                    "{weight:?} {style} comes from the explicit file"
                );
            }
        }
        // The same path resolved from a family (not explicit) still discovers
        // that family's styled faces.
        let resolved = StyleFonts::load_from_dirs(
            Some(&dir.join("JetBrainsMono-Regular.ttf")),
            false,
            text::JETBRAINS_FONT_FAMILY,
            "",
            std::slice::from_ref(&*dir),
        )
        .expect("fonts load");
        assert!(!Arc::ptr_eq(&resolved.regular, &resolved.bold));
    }

    #[test]
    fn symbol_fallback_off_resolves_empty_chain() {
        // The enable gate short-circuits before any font resolution, so a
        // disabled fallback never installs a face regardless of what is bundled
        // or on the host.
        assert!(resolve_symbol_fallback(false, None).is_empty());
    }

    #[test]
    fn symbol_fallback_default_on_resolves_bundled_chain() {
        // Out-of-the-box: enabled, no explicit override -> the bundled symbols
        // chain resolves (order explicit > bundled v3,v2 > host). The default
        // build bundles two faces (v3 + v2), so the chain has at least two.
        let chain = resolve_symbol_fallback(true, None);
        assert!(
            chain.len() >= 2,
            "enabled fallback with no override must resolve the bundled v3+v2 chain, got {}",
            chain.len()
        );
    }

    #[test]
    fn explicit_symbol_font_path_leads_the_chain() {
        // A valid explicit override loads and leads the chain (the bundled faces
        // still follow it to compose coverage).
        let path = bundled_regular_path();
        let chain = resolve_symbol_fallback(true, Some(&path));
        assert!(
            chain.len() >= 3,
            "explicit override must lead, with bundled v3+v2 following, got {}",
            chain.len()
        );
        let expected = std::fs::read(&path).expect("read explicit face");
        assert_eq!(
            chain[0].as_slice(),
            expected.as_slice(),
            "the explicit face is first in the chain"
        );
    }

    #[test]
    fn production_startup_coordinator_collects_once_for_symbols_and_emoji() {
        let dir = startup_fixture_dir();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/fonts/nerd-fonts-symbols/SymbolsNerdFontMono-Regular.ttf"),
            dir.join("SymbolsNerdFont-Regular.ttf"),
        )
        .expect("copy symbol fixture");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/fonts/color-emoji-colr-v1.ttf"),
            dir.join("NotoColorEmoji.ttf"),
        )
        .expect("copy emoji fixture");

        let inventory_factories = std::cell::Cell::new(0usize);
        let startup = resolve_startup_fonts_with(
            true,
            None,
            || {
                inventory_factories.set(inventory_factories.get() + 1);
                text::FontFileInventory::new(vec![dir.to_path_buf()])
            },
            |inventory| {
                let font = crate::emoji::discover_noto_color_emoji_in_inventory(inventory)
                    .and_then(|found| {
                        crate::emoji::EmojiFont::load_face(found.path, found.face_index).ok()
                    });
                EmojiRasterizer::new(font)
            },
        );

        assert_eq!(
            inventory_factories.get(),
            1,
            "the production coordinator must construct exactly one inventory"
        );
        assert_eq!(
            startup.inventory_collections, 1,
            "symbol and emoji resolution must trigger one shared tree walk"
        );
        assert!(
            startup.symbol_fallback.len() > text::resolve_bundled_symbol_fonts().len(),
            "the symbol consumer must resolve the host fixture"
        );
        assert!(
            startup.emoji_rasterizer.has_font(),
            "the emoji consumer must resolve the color fixture"
        );
    }

    #[test]
    fn zero_feature_applies_to_every_style_face_and_keeps_the_synthetic_mask() {
        let fonts =
            StyleFonts::load_from(None, false, text::JETBRAINS_FONT_FAMILY, "").expect("bundled");
        let zeroed = fonts.with_zero_feature(true);
        assert_eq!(zeroed.synthetic_mask(), fonts.synthetic_mask());
        for style in [
            FontStyle::Regular,
            FontStyle::Bold,
            FontStyle::Italic,
            FontStyle::BoldItalic,
        ] {
            assert_ne!(
                zeroed.font_for(style).glyph_id('0'),
                fonts.font_for(style).glyph_id('0'),
                "{style:?}"
            );
            let cleared = zeroed.with_zero_feature(false);
            assert_eq!(
                cleared.font_for(style).glyph_id('0'),
                fonts.font_for(style).glyph_id('0')
            );
        }

        // A single shared face (synthetic styles) stays shared after the toggle.
        let shared = StyleFonts::regular(
            text::load_bundled_style_for(text::JETBRAINS_FONT_FAMILY, FontStyle::Regular)
                .expect("bundled"),
        );
        let zeroed = shared.with_zero_feature(true);
        assert_eq!(zeroed.synthetic_mask(), (true, true, true));
        assert!(zeroed.font_for(FontStyle::Bold).has_zero_alternate());
    }

    /// Windows and macOS end to end: the installed resolver, the runtime worker
    /// thread and the real system fonts. A Latin-only primary face has no
    /// Hebrew, so the cluster path starts `Pending` and settles on a face that
    /// maps the letter instead of leaving the box. Segoe UI (Windows) and SF
    /// Hebrew (macOS) ship with every install.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn windows_hebrew_cluster_settles_on_a_system_script_face() {
        let primary = text::load_font().expect("bundled face loads");
        assert_eq!(primary.glyph_id('\u{05D0}').0, 0, "premise: no Hebrew");
        let mut atlas = text::GlyphAtlas::build(&primary, 20.0);
        atlas.set_fallback_fonts(Vec::new());
        install_runtime_symbol_resolver(&mut atlas, true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            match atlas.cluster_face(&primary, &['\u{05D0}']) {
                crate::atlas::ClusterFace::Pending => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the worker never answered"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                crate::atlas::ClusterFace::Fallback(face) => {
                    assert_ne!(face.glyph_id('\u{05D0}').0, 0);
                    break;
                }
                other => panic!("Hebrew did not resolve to a system face: {other:?}"),
            }
        }
        // With symbol fallback off the resolver is cleared, as for the chain.
        let mut off = text::GlyphAtlas::build(&primary, 20.0);
        install_runtime_symbol_resolver(&mut off, false);
        assert!(matches!(
            off.cluster_face(&primary, &['\u{05D0}']),
            crate::atlas::ClusterFace::Unavailable
        ));
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn check_system_cjk_runtime_fallback() {
        let primary = text::load_font().expect("bundled face loads");
        let samples = ['\u{4E2D}', '\u{3042}', '\u{30A2}', '\u{AC00}'];
        let mut atlas = text::GlyphAtlas::build(&primary, 20.0);
        atlas.set_fallback_fonts(Vec::new());
        install_runtime_symbol_resolver(&mut atlas, true);
        for ch in samples {
            assert_eq!(primary.glyph_id(ch).0, 0, "premise U+{:04X}", ch as u32);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            loop {
                match atlas.cluster_face(&primary, &[ch]) {
                    crate::atlas::ClusterFace::Pending => {
                        assert!(std::time::Instant::now() < deadline, "CJK worker timed out");
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    crate::atlas::ClusterFace::Fallback(face) => {
                        assert_ne!(face.glyph_id(ch).0, 0, "U+{:04X}", ch as u32);
                        break;
                    }
                    other => panic!("CJK U+{:04X} did not resolve: {other:?}", ch as u32),
                }
            }
        }
        let mut off = text::GlyphAtlas::build(&primary, 20.0);
        install_runtime_symbol_resolver(&mut off, false);
        for ch in samples {
            assert!(matches!(
                off.cluster_face(&primary, &[ch]),
                crate::atlas::ClusterFace::Unavailable
            ));
        }
    }

    /// The Windows CI leg uses installed stock CJK faces, never fixture paths.
    #[cfg(windows)]
    #[test]
    fn windows_cjk_runtime_fallback_settles_on_stock_faces() {
        check_system_cjk_runtime_fallback();
    }

    /// The macOS CI leg uses installed stock CJK faces, never fixture paths.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_cjk_runtime_fallback_settles_on_stock_faces() {
        check_system_cjk_runtime_fallback();
    }
}
