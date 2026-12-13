//! Design effects (Qt Design Studio, beta): a layer blur, a background blur and stacked
//! drop and inner shadows on an item, from `QtQuick.Studio.DesignEffects`.

use crate::Rgba;

/// The module that provides [`DesignEffect`].
pub const DESIGN_EFFECTS_MODULE: &str = "QtQuick.Studio.DesignEffects";

/// A `DesignDropShadow` or `DesignInnerShadow`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    /// An inner shadow instead of a drop shadow.
    pub inner: bool,
    pub blur: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub spread: f64,
    pub color: Rgba,
    pub visible: bool,
    /// Drop shadows only: draw the shadow behind a transparent item too.
    pub show_behind: bool,
}

impl Shadow {
    /// A shadow with Qt Design Studio's defaults: blur 4, offset 0 by 4, black at 25%.
    pub fn new(inner: bool) -> Self {
        Self {
            inner,
            blur: 4.,
            offset_x: 0.,
            offset_y: 4.,
            spread: 0.,
            color: default_shadow_color(),
            visible: true,
            show_behind: !inner,
        }
    }

    pub fn type_name(&self) -> &'static str {
        if self.inner {
            "DesignInnerShadow"
        } else {
            "DesignDropShadow"
        }
    }
}

pub(crate) fn default_shadow_color() -> Rgba {
    Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0x3f as f32 / 255.,
    }
}

/// A `DesignEffect` object inside an item.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignEffect {
    pub layer_blur: f64,
    pub layer_blur_visible: bool,
    pub background_blur: f64,
    pub background_blur_visible: bool,
    /// The id of the item behind, for the background blur.
    pub background_layer: Option<String>,
    pub shadows: Vec<Shadow>,
}

impl Default for DesignEffect {
    fn default() -> Self {
        Self {
            layer_blur: 0.,
            layer_blur_visible: true,
            background_blur: 0.,
            background_blur_visible: true,
            background_layer: None,
            shadows: Vec::new(),
        }
    }
}

impl DesignEffect {
    /// What Add Effects starts with: one drop shadow.
    pub fn with_drop_shadow() -> Self {
        Self {
            shadows: vec![Shadow::new(false)],
            ..Self::default()
        }
    }
}
