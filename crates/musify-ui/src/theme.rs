//! Color and size tokens (the former `src/styles/index.css`), the switchable accent and the fonts.

use std::borrow::Cow;

use gpui::{
    App, Background, BoxShadow, Canvas, Corners, Global, Hsla, Pixels, Rems, Rgba, Styled as _,
    Window, canvas, fill, hsla, linear_color_stop, linear_gradient, px, rems, rgb,
};
use gpui_component::{Theme as KitTheme, ThemeColor, ThemeMode};
use musify_core::settings::accents::{AccentPreset, DEFAULT_ACCENT, accent_preset};

/// Root font size the design is drawn for.
const BASE: f32 = 16.0;

/// A size of the design in pixels; follows the zoom of the interface.
pub fn u(pixels: f32) -> Rems {
    rems(pixels / BASE)
}

/// The same as [`u`] where real pixels are needed (canvas, comparisons with measured bounds).
pub fn upx(pixels: f32, window: &Window) -> Pixels {
    window.rem_size() * (pixels / BASE)
}

/// A gradient at `angle` degrees over a box of this shape, as CSS draws it: GPUI bends the angle and
/// the ends of a slanted gradient when the box is not square. The stops are `0.` to `1.`. The size
/// has to be the real one; where it is not known, a layer finds it out ([`slanted_layer`],
/// [`Accent::layer`]).
pub fn slanted(
    angle: f32,
    width: f32,
    height: f32,
    from: (Hsla, f32),
    to: (Hsla, f32),
) -> Background {
    let (bent, stretch) = bend(angle, width, height);
    let stop = |(color, at): (Hsla, f32)| linear_color_stop(color, 0.5 + (at - 0.5) * stretch);
    linear_gradient(bent, stop(from), stop(to))
}

/// The angle GPUI needs for a gradient at `angle` degrees, and how much longer it has to be. GPUI
/// measures along the side the gradient leans to more. Near 45° a box that is drawn a pixel larger
/// would lean to the other one, so the gradient is turned a little towards the long side there.
fn bend(angle: f32, width: f32, height: f32) -> (f32, f32) {
    let (mut x, mut y) = (angle.to_radians().sin(), -angle.to_radians().cos());
    let margin = 1. + (1.5 / width.min(height)).min(0.5);
    let (long, short) = if width > height {
        (x.abs(), &mut y)
    } else {
        (y.abs(), &mut x)
    };
    if width != height && short.abs() > long / margin && short.abs() < long * margin {
        *short = short.signum() * long / margin;
    }
    let length = x.hypot(y);
    let (x, y) = (x / length, y / length);
    let bent = if width > height {
        x.atan2(-y * width / height)
    } else {
        (x * height / width).atan2(-y)
    };
    let along = if x.abs() > y.abs() { width } else { height };
    let stretch = (width * x.abs() + height * y.abs()) / along;
    (bent.to_degrees(), stretch)
}

/// [`slanted`] behind the content of an element, whatever its size: as the first child.
pub fn slanted_layer(angle: f32, from: (Hsla, f32), to: (Hsla, f32), radius: f32) -> Canvas<()> {
    layer(Corners::all(radius), move |width, height| {
        slanted(angle, width, height, from, to)
    })
}

/// Fills an element with what `draw` gives for its real size.
fn layer(radii: Corners<f32>, draw: impl Fn(f32, f32) -> Background + 'static) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let (width, height) = (bounds.size.width, bounds.size.height);
            if width <= px(0.) || height <= px(0.) {
                return;
            }
            let round = width.min(height) / 2.;
            let radii = radii.map(|radius| upx(*radius, window).min(round));
            let background = draw(width / px(1.), height / px(1.));
            window.paint_quad(fill(bounds, background).corner_radii(radii));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Current zoom of the interface (1 = 100 %).
pub fn zoom(window: &Window) -> f32 {
    window.rem_size() / px(BASE)
}

pub fn backdrop() -> Hsla {
    rgb(0x050507).into()
}
pub fn surface() -> Hsla {
    rgb(0x111216).into()
}
pub fn elevated() -> Hsla {
    rgb(0x1c1d23).into()
}
pub fn highlight() -> Hsla {
    rgb(0x282a31).into()
}
pub fn press() -> Hsla {
    rgb(0x363944).into()
}
pub fn divider() -> Hsla {
    rgb(0x282a31).into()
}
pub fn text() -> Hsla {
    rgb(0xffffff).into()
}
pub fn subdued() -> Hsla {
    rgb(0xaaadb9).into()
}
pub fn muted() -> Hsla {
    rgb(0x747786).into()
}
pub fn danger() -> Hsla {
    rgb(0xf15e6c).into()
}
pub fn warning() -> Hsla {
    rgb(0xffa42b).into()
}
/// White with an opacity of 0…1 (`white/30`).
pub fn white(alpha: f32) -> Hsla {
    hsla(0., 0., 1., alpha)
}
/// Black with an opacity of 0…1 (`black/60`).
pub fn black(alpha: f32) -> Hsla {
    hsla(0., 0., 0., alpha)
}
/// A color from core (`0xRRGGBB`).
pub fn hex(color: u32) -> Hsla {
    rgb(color).into()
}

/// The color between two others (`t` 0…1), mixed in sRGB like CSS transitions.
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t <= 0. {
        return from;
    }
    if t >= 1. {
        return to;
    }
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    // Premultiplied, so that fading from transparent does not pass through grey.
    let alpha = a.a + (b.a - a.a) * t;
    let channel = |x: f32, y: f32| {
        if alpha <= 0. {
            0.
        } else {
            (x * a.a * (1. - t) + y * b.a * t) / alpha
        }
    };
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
    .into()
}

/// `filter: brightness(…)` of one color.
pub fn brighten(color: Hsla, factor: f32) -> Hsla {
    let c = Rgba::from(color);
    Rgba {
        r: (c.r * factor).min(1.),
        g: (c.g * factor).min(1.),
        b: (c.b * factor).min(1.),
        a: c.a,
    }
    .into()
}

/// The chosen accent. Everything filled uses [`Accent::fill`], lines and texts [`Accent::base`].
#[derive(Clone, Copy)]
pub struct Accent {
    /// Text, icons and outlines on the dark surfaces (`accent-500`).
    pub base: Hsla,
    /// Hover and light variants (`accent-400`).
    pub hover: Hsla,
    /// Pressed state (`accent-600`).
    pub press: Hsla,
    /// Text and icons on filled accent surfaces.
    pub on: Hsla,
    stops: Option<[Hsla; 2]>,
}

impl Accent {
    fn from_preset(preset: &AccentPreset) -> Self {
        Self {
            base: hex(preset.s500),
            hover: hex(preset.s400),
            press: hex(preset.s600),
            on: hex(preset.on_accent),
            stops: preset.stops.map(|[from, to]| [hex(from), hex(to)]),
        }
    }

    /// The preset with this id, for the choice in the settings.
    pub fn preset(id: &str) -> Self {
        Self::from_preset(accent_preset(id))
    }

    /// Filled surfaces as wide as high: play buttons, dots.
    pub fn fill(&self) -> Background {
        self.fill_bright(1., 1., 1.)
    }

    /// The filled surface of an element of any size, as its first child. `factor` is a
    /// `filter: brightness(…)`; hovered buttons use 1.1.
    pub fn layer(self, factor: f32, radius: f32) -> Canvas<()> {
        self.layer_with(factor, Corners::all(radius))
    }

    /// [`Accent::layer`] with a radius for each corner.
    pub fn layer_with(self, factor: f32, radii: Corners<f32>) -> Canvas<()> {
        layer(radii, move |width, height| {
            self.fill_bright(width, height, factor)
        })
    }

    /// Filled surfaces of exactly this shape; only the ratio counts.
    pub fn fill_bright(&self, width: f32, height: f32, factor: f32) -> Background {
        match self.stops {
            Some([from, to]) => slanted(
                135.,
                width,
                height,
                (brighten(from, factor), 0.),
                (brighten(to, factor), 1.),
            ),
            None => brighten(self.base, factor).into(),
        }
    }

    /// `accent-soft`: the accent at 22 %.
    pub fn soft(&self) -> Hsla {
        self.base.opacity(0.22)
    }
}

struct Current(Accent);

impl Global for Current {}

pub trait ThemeExt {
    fn accent(&self) -> Accent;
}

impl ThemeExt for App {
    fn accent(&self) -> Accent {
        self.try_global::<Current>()
            .map_or_else(|| Accent::preset(DEFAULT_ACCENT), |current| current.0)
    }
}

const FONTS: [&[u8]; 12] = [
    include_bytes!("../../../assets/fonts/Figtree-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Figtree-Medium.ttf"),
    include_bytes!("../../../assets/fonts/Figtree-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/Figtree-Bold.ttf"),
    include_bytes!("../../../assets/fonts/Figtree-ExtraBold.ttf"),
    include_bytes!("../../../assets/fonts/Figtree-Black.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeTight-Bold.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeTight-ExtraBold.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeTight-Black.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeLoose-Bold.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeLooser-Bold.ttf"),
    include_bytes!("../../../assets/fonts/FigtreeLoosest-Bold.ttf"),
];

pub const FONT: &str = "Figtree";

/// Loads the fonts and sets the look of the text fields from the kit. Once, before the first window.
pub fn init(accent_id: &str, zoom: f32, cx: &mut App) {
    let fonts = FONTS.iter().map(|font| Cow::Borrowed(*font)).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        log::error!("cannot load the fonts: {error:#}");
    }
    // The mode first: changing it loads the kit's own colors.
    KitTheme::update(cx, |theme| {
        theme.mode = ThemeMode::Dark;
        theme.font_family = FONT.into();
        theme.radius = px(6.);
    });
    set_accent(accent_id, cx);
    set_zoom(zoom, cx);
}

pub fn set_accent(id: &str, cx: &mut App) {
    let accent = Accent::preset(id);
    cx.set_global(Current(accent));
    let mut colors: ThemeColor = *ThemeColor::dark();
    colors.background = backdrop();
    colors.foreground = text();
    colors.muted_foreground = muted();
    colors.border = highlight();
    colors.accent = highlight();
    colors.accent_foreground = text();
    colors.primary = accent.base;
    colors.primary_foreground = accent.on;
    colors.caret = text();
    colors.selection = accent.base.opacity(0.4);
    KitTheme::update(cx, |theme| theme.colors = colors);
    cx.refresh_windows();
}

/// The kit's `Root` sets the root font size from the theme on every frame, so zoom goes through it.
pub fn set_zoom(zoom: f32, cx: &mut App) {
    KitTheme::update(cx, |theme| theme.font_size = px(BASE * zoom));
    cx.refresh_windows();
}

/// `0 y blur rgb(0 0 0 / alpha)`, in design pixels. GPUI takes the standard deviation of the blur,
/// which is half of what CSS calls its radius.
pub fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), black(alpha)).blur_radius(px(blur / 2.))
}

/// The shadow under covers: `0 8px 24px rgb(0 0 0 / 0.5)`.
pub fn cover_shadow() -> Vec<BoxShadow> {
    vec![shadow(8., 24., 0.5)]
}

/// Tailwind's `shadow-xl` (menus, toasts, play buttons).
pub fn shadow_xl() -> Vec<BoxShadow> {
    vec![
        shadow(20., 25., 0.1).spread_radius(px(-5.)),
        shadow(8., 10., 0.1).spread_radius(px(-6.)),
    ]
}

/// Tailwind's `shadow-2xl` (dialogs).
pub fn shadow_2xl() -> Vec<BoxShadow> {
    vec![shadow(25., 50., 0.25).spread_radius(px(-12.))]
}

/// Tailwind's `shadow` (thumbs of sliders and switches).
pub fn shadow_sm() -> Vec<BoxShadow> {
    vec![
        shadow(1., 3., 0.1),
        shadow(1., 2., 0.1).spread_radius(px(-1.)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where on the gradient GPUI's shader puts a point of the drawn box.
    fn drawn(angle: f32, stretch: f32, (w, h): (f32, f32), (x, y): (f32, f32)) -> f32 {
        let (mut dx, mut dy) = (angle.to_radians().sin(), -angle.to_radians().cos());
        if w > h {
            dy *= h / w;
        } else {
            dx *= w / h;
        }
        let across = ((x - w / 2.) * dx + (y - h / 2.) * dy) / dx.hypot(dy);
        let along = if dx.abs() > dy.abs() { w } else { h };
        0.5 + across / along / stretch
    }

    /// Where CSS puts it.
    fn wanted(angle: f32, (w, h): (f32, f32), (x, y): (f32, f32)) -> f32 {
        let (dx, dy) = (angle.to_radians().sin(), -angle.to_radians().cos());
        0.5 + ((x - w / 2.) * dx + (y - h / 2.) * dy) / (w * dx.abs() + h * dy.abs())
    }

    #[test]
    fn gradients_run_as_in_css_even_when_the_box_is_rounded_to_whole_pixels() {
        let boxes: [(f32, f32); 9] = [
            (77., 4.),
            (4., 90.),
            (160., 40.),
            (159., 40.),
            (40., 24.),
            (1280., 24.),
            (28., 130.),
            (296., 209.),
            (56., 56.),
        ];
        for angle in [135., 160., 200., 90., 180.] {
            for (w, h) in boxes {
                // Thin bars only have the 135° of the accent.
                if w.min(h) < 100. && ![135., 90., 180.].contains(&angle) {
                    continue;
                }
                let (bent, stretch) = bend(angle, w, h);
                for (more_w, more_h) in [(0., 0.), (0.6, 0.), (0., 0.6), (-0.6, 0.), (0., -0.6)] {
                    let size = (w + more_w, h + more_h);
                    for (x, y) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.), (0.3, 0.6)] {
                        let point = (size.0 * x, size.1 * y);
                        let off = drawn(bent, stretch, size, point) - wanted(angle, size, point);
                        let allowed = if size == (w, h) { 0.02 } else { 0.04 };
                        assert!(
                            off.abs() < allowed,
                            "{angle}° over {size:?} at {point:?} is off by {off}"
                        );
                    }
                }
            }
        }
    }
}
