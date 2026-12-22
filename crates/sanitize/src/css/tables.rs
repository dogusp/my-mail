//! The allow-lists of CSS: the properties, functions, units, selectors and media queries a message
//! may use, and the named colours (to tell whether a message sets its own).

/// Properties a message may set: presentation only. Not here, so removed: `position`, its offsets
/// and `z-index` (laying one part of the message over another, such as a false button over a real
/// one), `transform`, `filter`, `clip-path`, `mask` (the same by other means, or SVG by `url()`),
/// `content` (text that is seen but is not in the message), `cursor`, `behavior`, `-moz-binding`,
/// `animation`, `transition`, `zoom`, `opacity` (an unseen link over
/// another; `value` turns it into `visibility`), `pointer-events`, `unicode-bidi` (text shown backwards),
/// `border-image`, `background-attachment`, custom properties (a value could be put together
/// where it is not checked), Outlook's `mso-*` (which only Word reads), and everything not named.
pub(crate) const PROPERTIES: &[&str] = &[
    "-webkit-text-size-adjust",
    "align-content",
    "align-items",
    "align-self",
    "aspect-ratio",
    "background",
    "background-clip",
    "background-color",
    "background-image",
    "background-origin",
    "background-position",
    "background-position-x",
    "background-position-y",
    "background-repeat",
    "background-size",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-width",
    "box-shadow",
    "box-sizing",
    "caption-side",
    "clear",
    "color",
    "column-gap",
    "direction",
    "display",
    "empty-cells",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font",
    "font-family",
    "font-feature-settings",
    "font-kerning",
    "font-size",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-weight",
    "gap",
    "height",
    "hyphens",
    "justify-content",
    "letter-spacing",
    "line-height",
    "list-style",
    "list-style-image",
    "list-style-position",
    "list-style-type",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "object-fit",
    "object-position",
    "order",
    "outline",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow",
    "overflow-wrap",
    "overflow-x",
    "overflow-y",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "row-gap",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-decoration-color",
    "text-decoration-line",
    "text-decoration-style",
    "text-indent",
    "text-overflow",
    "text-shadow",
    "text-size-adjust",
    "text-transform",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
];

/// Properties whose value may hold an image (`url()` or a gradient).
pub(crate) const IMAGE_PROPERTIES: &[&str] = &[
    "background",
    "background-image",
    "list-style",
    "list-style-image",
];

/// Properties that set a colour or a background: a message that sets any of them to a colour or
/// an image is shown on white paper (DESIGN §3.1, "HTML colours").
pub(crate) const COLOUR_PROPERTIES: &[&str] = &[
    "background",
    "background-color",
    "background-image",
    "color",
];

/// Functions that compute a colour.
pub(crate) const COLOUR_FUNCTIONS: &[&str] = &[
    "color",
    "color-mix",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "rgb",
    "rgba",
];

/// Functions that make an image without loading anything.
pub(crate) const GRADIENT_FUNCTIONS: &[&str] = &[
    "-webkit-linear-gradient",
    "-webkit-radial-gradient",
    "-webkit-repeating-linear-gradient",
    "-webkit-repeating-radial-gradient",
    "conic-gradient",
    "linear-gradient",
    "radial-gradient",
    "repeating-conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
];

/// Functions that compute a number or a length.
pub(crate) const MATH_FUNCTIONS: &[&str] = &["-webkit-calc", "calc", "clamp", "max", "min"];

/// Units a dimension may have. Not `vh`, `vmin` and `vmax`: the viewer sizes itself to the message,
/// and a message as high as the viewer would grow without end.
pub(crate) const UNITS: &[&str] = &[
    "ch", "cm", "deg", "em", "ex", "fr", "grad", "in", "mm", "pc", "pt", "px", "q", "rad", "rem",
    "turn", "vw",
];

/// CSS Color 4's named colours. `transparent` and `currentcolor` set no colour of their own and
/// system colours (`windowtext`) follow the viewer's colour scheme, so neither is here.
pub(crate) const NAMED_COLOURS: &[&str] = &[
    "aliceblue",
    "antiquewhite",
    "aqua",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "black",
    "blanchedalmond",
    "blue",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "gray",
    "green",
    "greenyellow",
    "grey",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "lime",
    "limegreen",
    "linen",
    "magenta",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "navy",
    "oldlace",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "rebeccapurple",
    "red",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "sienna",
    "silver",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "white",
    "whitesmoke",
    "yellow",
    "yellowgreen",
];

/// Words of a media query besides its features and `screen`.
pub(crate) const MEDIA_WORDS: &[&str] = &["all", "and", "not", "only", "or"];

/// Features a media query may ask about: the width of the viewer, its sharpness and the screen. Not
/// the viewer's height or orientation: it is as high as the message, so such a rule could change the
/// height it asks about, back and forth. Not
/// `prefers-color-scheme`: a message with colours is shown on white paper in both themes (DESIGN
/// §3.1), so its dark variant would be wrong. Rules that ask about anything else are removed.
pub(crate) const MEDIA_FEATURES: &[&str] = &[
    "-webkit-device-pixel-ratio",
    "-webkit-max-device-pixel-ratio",
    "-webkit-min-device-pixel-ratio",
    "device-height",
    "device-width",
    "max-device-height",
    "max-device-width",
    "max-resolution",
    "max-width",
    "min-device-height",
    "min-device-width",
    "min-resolution",
    "min-width",
    "resolution",
    "width",
];

/// Pseudo-classes a selector may use. Pseudo-elements are not kept: `::before` and `::after` show
/// nothing without `content`.
pub(crate) const PSEUDO_CLASSES: &[&str] = &[
    "active",
    "any-link",
    "empty",
    "first-child",
    "first-of-type",
    "focus",
    "hover",
    "last-child",
    "last-of-type",
    "link",
    "only-child",
    "only-of-type",
    "visited",
];

/// Pseudo-classes that depend on what the reader does. A picture in such a rule would load at
/// that moment and tell the sender about it, so these rules keep neither pictures nor `display`.
pub(crate) const INTERACTIVE: &[&str] = &["active", "focus", "hover", "visited"];

/// Pseudo-classes that count.
pub(crate) const NTH_FUNCTIONS: &[&str] = &[
    "nth-child",
    "nth-last-child",
    "nth-last-of-type",
    "nth-of-type",
];

/// Whether a sorted table holds `name` (already lower case).
pub(crate) fn has(table: &[&str], name: &str) -> bool {
    table.binary_search(&name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_is_sorted_for_binary_search() {
        for table in [
            PROPERTIES,
            IMAGE_PROPERTIES,
            COLOUR_PROPERTIES,
            COLOUR_FUNCTIONS,
            GRADIENT_FUNCTIONS,
            MATH_FUNCTIONS,
            UNITS,
            NAMED_COLOURS,
            MEDIA_WORDS,
            MEDIA_FEATURES,
            PSEUDO_CLASSES,
            INTERACTIVE,
            NTH_FUNCTIONS,
        ] {
            assert!(
                table.windows(2).all(|pair| pair[0] < pair[1]),
                "{:?}",
                &table[..2]
            );
        }
        assert_eq!(NAMED_COLOURS.len(), 148);
        for name in IMAGE_PROPERTIES.iter().chain(COLOUR_PROPERTIES) {
            assert!(has(PROPERTIES, name), "{name}");
        }
    }

    #[test]
    fn nothing_that_loads_or_overlays_is_allowed() {
        for property in [
            "position",
            "unicode-bidi",
            "behavior",
            "-moz-binding",
            "content",
            "cursor",
            "top",
            "left",
            "right",
            "bottom",
            "inset",
            "z-index",
            "transform",
            "filter",
            "clip-path",
            "mask",
            "animation",
            "transition",
            "zoom",
            "border-image",
            "background-attachment",
            "--custom",
            "mso-hide",
            "pointer-events",
            "src",
            "-webkit-mask-image",
        ] {
            assert!(!has(PROPERTIES, property), "{property}");
        }
        for function in [
            "url",
            "expression",
            "image-set",
            "element",
            "var",
            "env",
            "attr",
            "src",
        ] {
            assert!(!has(COLOUR_FUNCTIONS, function));
            assert!(!has(GRADIENT_FUNCTIONS, function));
            assert!(!has(MATH_FUNCTIONS, function));
        }
        assert!(!has(MEDIA_FEATURES, "prefers-color-scheme"));
    }
}
