use super::kotlin_is_up_to_date;
use crate::theme::{BUTTON, BUTTON_POINTED_AT, Theme, ThemePalette};
use meh_testing::generated_file_is_current;
use serde_json::json;
use std::collections::BTreeMap;

const FOR_THE_PAGE: &str = "../../web/conversation/dev/looks.ts";
const BUTTONS: &str = "../../web/conversation/src/buttons.css";
const FOR_A_CHECK: &str = "../meh-pages/looks.json";
const FOR_SWIFT: &str = "../../ios/Meh/Theme.swift";

fn slug(theme: Theme) -> String {
    let slug = serde_json::to_value(theme).unwrap();
    slug.as_str().unwrap().to_owned()
}

fn every_look() -> impl Iterator<Item = (Theme, ThemePalette)> {
    let all = Theme::ALL.into_iter().skip(1);
    all.map(|theme| (theme, ThemePalette::of(theme, true)))
}

fn looks_for_the_page() -> String {
    let looks: String = every_look()
        .map(|(theme, look)| {
            let look = serde_json::to_string(&look).unwrap();
            format!("  {}: {look},\n", slug(theme))
        })
        .collect();
    format!(
        "import type {{ Look }} from \"../src/proto.ts\";\n\nexport const looks = {{\n{looks}}} satisfies Record<string, Look>;\n"
    )
}

fn looks_for_a_check() -> String {
    let looks = [("dark", true), ("light", false)]
        .map(|(name, is_dark)| (name, ThemePalette::of(Theme::System, is_dark)));
    let styles = looks.map(|(name, look)| (name, look.page_style()));
    let mut all = json!({"looks": BTreeMap::from(looks), "styles": BTreeMap::from(styles)});
    all.sort_all_objects();
    serde_json::to_string_pretty(&all).unwrap() + "\n"
}

pub(super) fn camel_case(name: &str) -> String {
    let mut words = name.split('_');
    let first = words.next().unwrap_or_default().to_owned();
    words.fold(first, |all, word| {
        let (start, rest) = word.split_at(1);
        all + &start.to_uppercase() + rest
    })
}

fn colours(look: &ThemePalette) -> BTreeMap<String, String> {
    let colours = serde_json::to_value(look.colours).unwrap();
    serde_json::from_value(colours).unwrap()
}

fn mobile_colours(look: &ThemePalette) -> BTreeMap<String, String> {
    let mut all = colours(look);
    let inverted = serde_json::to_value(look.other_way_round()).unwrap();
    let inverted: BTreeMap<String, String> = serde_json::from_value(inverted).unwrap();
    all.insert("toast_quiet".into(), inverted["quiet"].clone());
    all.insert("toast_failed".into(), inverted["failed"].clone());
    all.insert("toast_raise".into(), inverted["raise_3"].clone());
    all
}

fn buttons_for_the_page() -> String {
    let tint = |opacity: f64, on: &str| {
        let percent = opacity * 100.;
        format!("color-mix(in srgb, var(--button-tint) {percent}%, {on})")
    };
    format!(
        ":root {{\n  --button: {};\n  --button-pointed-at: {};\n  --pop-pointed-at: {};\n  --pop-chosen: {};\n}}\n",
        tint(BUTTON, "transparent"),
        tint(BUTTON_POINTED_AT, "transparent"),
        tint(BUTTON, "var(--pop)"),
        tint(BUTTON_POINTED_AT, "var(--pop)")
    )
}

fn looks_for_swift() -> String {
    let lines = |line: &dyn Fn(Theme) -> String| Theme::ALL.map(line).concat();
    let cases = lines(&|theme| {
        let slug = slug(theme);
        format!("    case {} = \"{slug}\"\n", camel_case(&slug))
    });
    let names = lines(&|theme| {
        format!(
            "        case .{}: \"{}\"\n",
            camel_case(&slug(theme)),
            theme.name()
        )
    });
    let fields: String = mobile_colours(&ThemePalette::of(Theme::System, true))
        .keys()
        .map(|name| format!("    let {}: Color\n", camel_case(name)))
        .collect();
    let picks: String = every_look()
        .map(|(theme, _)| camel_case(&slug(theme)))
        .map(|name| format!("        case .{name}: {name}\n"))
        .collect();
    let looks: String = every_look()
        .map(|(theme, look)| {
            let colours: Vec<_> = mobile_colours(&look)
                .iter()
                .map(|(name, colour)| {
                    let hex = colour.trim_start_matches('#');
                    format!("        {}: Color(hex: 0x{hex})", camel_case(name))
                })
                .collect();
            format!(
                "\n    static let {} = Look(\n        isDark: {},\n{}\n    )\n",
                camel_case(&slug(theme)),
                look.is_dark,
                colours.join(",\n")
            )
        })
        .collect();
    format!(
        "import SwiftUI

enum Theme: String, CaseIterable, Identifiable, Sendable {{
{cases}
    var id: String {{ rawValue }}

    var name: String {{
        switch self {{
{names}        }}
    }}
}}

struct Look: Equatable, Sendable {{
    let isDark: Bool
{fields}
    var button: Color {{ buttonTint.opacity({BUTTON}) }}
    var buttonPointedAt: Color {{ buttonTint.opacity({BUTTON_POINTED_AT}) }}
    var popChosen: Color {{ pop.mix(with: buttonTint, by: {BUTTON_POINTED_AT}, in: .device) }}

    static func of(_ theme: Theme, _ system: ColorScheme) -> Look {{
        switch theme {{
        case .system: system == .dark ? mehDark : mehLight
{picks}        }}
    }}
{looks}}}
"
    )
}

fn looks_for_kotlin() -> String {
    let cases = Theme::ALL
        .map(|theme| {
            let slug = slug(theme);
            let name = camel_case(&slug);
            format!("    {name}(\"{slug}\", \"{}\")", theme.name())
        })
        .join(",\n");
    let fields: String = mobile_colours(&ThemePalette::of(Theme::System, true))
        .keys()
        .map(|name| format!("    val {}: Color,\n", camel_case(name)))
        .collect();
    let looks: String = every_look()
        .map(|(theme, look)| {
            let colours: String = mobile_colours(&look)
                .iter()
                .map(|(name, colour)| {
                    let hex = colour.trim_start_matches('#');
                    format!("            {} = Color(0xff{hex}),\n", camel_case(name))
                })
                .collect();
            format!(
                "\n        val {} = Look(\n            isDark = {},\n{colours}        )\n",
                camel_case(&slug(theme)),
                look.is_dark
            )
        })
        .collect();
    let picks: String = every_look()
        .map(|(theme, _)| camel_case(&slug(theme)))
        .map(|name| format!("            Theme.{name} -> {name}\n"))
        .collect();
    format!(
        "import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver

enum class Theme(val slug: String, val label: String) {{
{cases};

    companion object {{
        fun from(slug: String?) = when (slug) {{
            \"dark\" -> mehDark
            \"light\" -> mehLight
            else -> entries.firstOrNull {{ it.slug == slug }} ?: system
        }}
    }}
}}

data class Look(
    val isDark: Boolean,
{fields}) {{
    val button get() = buttonTint.copy(alpha = {BUTTON}f)
    val buttonPointedAt get() = buttonTint.copy(alpha = {BUTTON_POINTED_AT}f)
    val popChosen get() = buttonPointedAt.compositeOver(pop)

    companion object {{
        fun of(theme: Theme, systemIsDark: Boolean) = when (theme) {{
            Theme.system -> if (systemIsDark) mehDark else mehLight
{picks}        }}
{looks}    }}
}}
"
    )
}

#[test]
fn every_app_has_the_same_colours() {
    generated_file_is_current(FOR_THE_PAGE, &looks_for_the_page());
    generated_file_is_current(FOR_A_CHECK, &looks_for_a_check());
    generated_file_is_current(BUTTONS, &buttons_for_the_page());
    generated_file_is_current(FOR_SWIFT, &looks_for_swift());
    kotlin_is_up_to_date("Theme.kt", &looks_for_kotlin());
}
