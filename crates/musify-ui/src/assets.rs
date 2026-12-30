//! The pictures built into the program: icons and the logo.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

use crate::icon_names::Icon;

/// Serves `icons/<name>.svg`, optionally as `icons/<name>.svg?stroke=1.5&fill`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let Some(rest) = path.strip_prefix("icons/") else {
            return Ok(None);
        };
        let (file, options) = rest.split_once('?').unwrap_or((rest, ""));
        let Some(svg) = file.strip_suffix(".svg").and_then(Icon::svg) else {
            return Ok(None);
        };
        if options.is_empty() {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        let mut svg = svg.to_owned();
        for option in options.split('&') {
            if option == "fill" {
                svg = svg.replacen("fill=\"none\"", "fill=\"#000\"", 1);
            } else if let Some(width) = option.strip_prefix("stroke=") {
                svg = svg.replace("stroke-width=\"2\"", &format!("stroke-width=\"{width}\""));
            }
        }
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// The logo in full color, as SVG.
pub const LOGO: &[u8] = include_bytes!("../../../assets/logo/musify.svg");
/// The simpler logo for sizes up to 50 px.
pub const LOGO_SMALL: &[u8] = include_bytes!("../../../assets/logo/musify-small.svg");

#[cfg(test)]
mod tests {
    use super::*;

    fn load(path: &str) -> String {
        let bytes = Assets.load(path).unwrap().expect("an icon");
        String::from_utf8(bytes.into_owned()).unwrap()
    }

    #[test]
    fn icons_with_options() {
        assert!(load("icons/play.svg").contains("stroke-width=\"2\""));
        let filled = load("icons/play.svg?stroke=0&fill");
        assert!(filled.contains("fill=\"#000\"") && filled.contains("stroke-width=\"0\""));
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
