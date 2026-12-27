//! Pluggable face provider registry separating open/native core faces from
//! third-party compatibility faces.

use kontra_ui_model as ui;

use crate::{decentsampler, native, sfz};

/// Whether a face renderer belongs to the open/native core or third-party compat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceTier {
    /// Core faces shipped with `kontra-core`: Native Auto-Macro, SFZ, DecentSampler.
    Core,
    /// Compatibility faces for third-party formats: Kontakt/NUI, UVI Lua, Ample, Toontrack.
    Compat,
}

/// Request payload dispatched through [`FaceRendererRegistry`].
pub enum FaceRequest<'a> {
    Native(&'a native::NativeFaceSpec),
    Sfz {
        title: &'a str,
        controls: &'a [kontra_format_sfz::ControlSpec],
    },
    DecentSampler {
        spec: &'a kontra_format_decentsampler::ui::UiSpec,
    },
    /// Extension point for externally registered face builders.
    Custom {
        id: &'a str,
        payload: &'a str,
    },
}

/// Metadata + builder contract for one instrument face provider.
pub trait FaceProvider: Send + Sync + 'static {
    /// Stable lowercase provider slug (e.g. `"native"`, `"sfz"`, `"decentsampler"`, `"kontakt"`).
    fn id(&self) -> &'static str;
    /// Open core vs. third-party compatibility tier.
    fn tier(&self) -> FaceTier;
    /// Attempts to build a [`ui::Interface`] for `request`; returns `None` if this
    /// provider does not handle `request`.
    fn build(
        &self,
        request: &FaceRequest<'_>,
        meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface>;
}

/// Core provider: native `.kontra` Auto-Macro default face.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeFaceProvider;

impl FaceProvider for NativeFaceProvider {
    fn id(&self) -> &'static str {
        "native"
    }

    fn tier(&self) -> FaceTier {
        FaceTier::Core
    }

    fn build(
        &self,
        request: &FaceRequest<'_>,
        _meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface> {
        let FaceRequest::Native(spec) = request else {
            return None;
        };
        Some(native::build(spec))
    }
}

/// Core provider: SFZ `<control>` CC rack face.
#[derive(Clone, Copy, Debug, Default)]
pub struct SfzFaceProvider;

impl FaceProvider for SfzFaceProvider {
    fn id(&self) -> &'static str {
        "sfz"
    }

    fn tier(&self) -> FaceTier {
        FaceTier::Core
    }

    fn build(
        &self,
        request: &FaceRequest<'_>,
        _meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface> {
        let FaceRequest::Sfz { title, controls } = request else {
            return None;
        };
        Some(sfz::from_controls(title, controls))
    }
}

/// Core provider: DecentSampler `<ui>` face.
#[derive(Clone, Copy, Debug, Default)]
pub struct DecentSamplerFaceProvider;

impl FaceProvider for DecentSamplerFaceProvider {
    fn id(&self) -> &'static str {
        "decentsampler"
    }

    fn tier(&self) -> FaceTier {
        FaceTier::Core
    }

    fn build(
        &self,
        request: &FaceRequest<'_>,
        meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface> {
        let FaceRequest::DecentSampler { spec } = request else {
            return None;
        };
        Some(decentsampler::from_ui_spec(spec, meta))
    }
}

/// Declarative registration entry for stateful compat face engines (KSP/NUI,
/// UVI Lua, Ample, Toontrack) that build live sessions from compiled scripts or kits.
#[derive(Clone, Copy, Debug)]
pub struct CompatFaceDescriptor {
    id: &'static str,
}

impl CompatFaceDescriptor {
    #[must_use]
    pub const fn new(id: &'static str) -> Self {
        Self { id }
    }
}

impl FaceProvider for CompatFaceDescriptor {
    fn id(&self) -> &'static str {
        self.id
    }

    fn tier(&self) -> FaceTier {
        FaceTier::Compat
    }

    fn build(
        &self,
        _request: &FaceRequest<'_>,
        _meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface> {
        None
    }
}

/// Composable registry of [`FaceProvider`]s separating core faces from compat faces.
#[derive(Default)]
pub struct FaceRendererRegistry {
    providers: Vec<Box<dyn FaceProvider>>,
}

impl FaceRendererRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry containing only open/native core faces (`native`, `sfz`, `decentsampler`).
    #[must_use]
    pub fn core() -> Self {
        let mut reg = Self::new();
        reg.register(NativeFaceProvider);
        reg.register(SfzFaceProvider);
        reg.register(DecentSamplerFaceProvider);
        reg
    }

    /// Registry containing both core faces and third-party compat face providers
    /// (when the `compat` feature is enabled; equivalent to [`Self::core`] otherwise).
    #[must_use]
    pub fn full() -> Self {
        #[cfg(feature = "compat")]
        {
            let mut reg = Self::core();
            reg.register(CompatFaceDescriptor::new("kontakt"));
            reg.register(CompatFaceDescriptor::new("lua"));
            reg.register(CompatFaceDescriptor::new("ample"));
            reg.register(CompatFaceDescriptor::new("toontrack"));
            reg
        }
        #[cfg(not(feature = "compat"))]
        {
            Self::core()
        }
    }

    pub fn register<P: FaceProvider>(&mut self, provider: P) -> &mut Self {
        self.providers.push(Box::new(provider));
        self
    }

    #[must_use]
    pub fn providers(&self) -> &[Box<dyn FaceProvider>] {
        &self.providers
    }

    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<&dyn FaceProvider> {
        self.providers
            .iter()
            .find(|p| p.id().eq_ignore_ascii_case(id))
            .map(Box::as_ref)
    }

    pub fn by_tier(&self, tier: FaceTier) -> impl Iterator<Item = &dyn FaceProvider> {
        self.providers
            .iter()
            .filter(move |p| p.tier() == tier)
            .map(Box::as_ref)
    }

    /// Dispatches `request` to the first registered [`FaceProvider`] that handles it.
    #[must_use]
    pub fn build(
        &self,
        request: &FaceRequest<'_>,
        meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Option<ui::Interface> {
        self.providers.iter().find_map(|p| p.build(request, meta))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_registry_builds_native_and_sfz_without_compat_providers() {
        let core = FaceRendererRegistry::core();
        assert_eq!(core.by_tier(FaceTier::Core).count(), 3);
        assert_eq!(core.by_tier(FaceTier::Compat).count(), 0);
        assert!(core.by_id("kontakt").is_none());

        let native_spec = native::NativeFaceSpec {
            title: "Core Synth".into(),
            ..Default::default()
        };
        let iface = core
            .build(&FaceRequest::Native(&native_spec), &|_| None)
            .expect("native face built");
        assert_eq!(iface.validate(), Ok(()));
        assert_eq!(iface.stock_skin, ui::StockSkin::Minimal);

        let sfz_ctrls = [kontra_format_sfz::ControlSpec {
            cc: 1,
            label: "Dynamics".into(),
            initial: 100.0,
        }];
        let sfz_iface = core
            .build(
                &FaceRequest::Sfz {
                    title: "Strings",
                    controls: &sfz_ctrls,
                },
                &|_| None,
            )
            .expect("sfz face built");
        assert_eq!(sfz_iface.validate(), Ok(()));
        assert_eq!(sfz_iface.stock_skin, ui::StockSkin::Minimal);

        let full = FaceRendererRegistry::full();
        #[cfg(feature = "compat")]
        {
            assert_eq!(full.by_tier(FaceTier::Compat).count(), 4);
            assert!(full.by_id("kontakt").is_some());
        }
        #[cfg(not(feature = "compat"))]
        {
            assert_eq!(full.by_tier(FaceTier::Compat).count(), 0);
            assert!(full.by_id("kontakt").is_none());
        }
    }
}
