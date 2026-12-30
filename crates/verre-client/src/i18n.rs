//! The web UI's translations (`apps/web/src/i18n`), generated into JSON by
//! `scripts/gen-native-assets.mjs`, plus the few messages only the native app says.

use std::{collections::HashMap, sync::OnceLock};

const SOURCE: &str = include_str!("../assets/i18n.json");
const NATIVE: &str = include_str!("../assets/native-i18n.json");

type Catalogue = HashMap<String, HashMap<String, String>>;

fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| {
        let parse = |source| -> Catalogue {
            serde_json::from_str(source).expect("the translations are valid JSON")
        };
        let mut catalogue = parse(SOURCE);
        for (locale, messages) in parse(NATIVE) {
            catalogue.entry(locale).or_default().extend(messages);
        }
        catalogue
    })
}

/// The message for `key` in `locale`, else in English, else the key itself.
pub fn lookup(locale: &str, key: &str) -> &'static str {
    let catalogue = catalogue();
    catalogue
        .get(locale)
        .and_then(|messages| messages.get(key))
        .or_else(|| catalogue.get("en").and_then(|messages| messages.get(key)))
        .map_or_else(
            || {
                debug_assert!(false, "unknown message {key}");
                ""
            },
            String::as_str,
        )
}

pub fn known(key: &str) -> bool {
    catalogue()
        .get("en")
        .is_some_and(|messages| messages.contains_key(key))
}

/// Every message key.
pub fn keys() -> impl Iterator<Item = &'static str> {
    catalogue()
        .get("en")
        .into_iter()
        .flat_map(|messages| messages.keys().map(String::as_str))
}

/// Fills `{name}` placeholders; unknown names stay as written.
pub fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let name_end = rest[1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map(|end| end + 1);
        match name_end {
            Some(end) if end > 1 && rest[end..].starts_with('}') => {
                let name = &rest[1..end];
                match vars.iter().find(|(key, _)| *key == name) {
                    Some((_, value)) => out.push_str(value),
                    None => out.push_str(&rest[..=end]),
                }
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn translate(locale: &str, key: &str, vars: &[(&str, &str)]) -> String {
    let template = lookup(locale, key);
    if vars.is_empty() {
        template.to_owned()
    } else {
        fill(template, vars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_every_english_message() {
        let en = &catalogue()["en"];
        for locale in crate::prefs::LOCALES {
            let messages = &catalogue()[locale];
            let missing: Vec<_> = en
                .keys()
                .filter(|key| !messages.contains_key(*key))
                .collect();
            assert!(missing.is_empty(), "{locale} lacks {missing:?}");
        }
    }

    #[test]
    fn placeholders_fill_like_the_web() {
        assert_eq!(
            fill("{n} of {total}", &[("n", "1"), ("total", "2")]),
            "1 of 2"
        );
        assert_eq!(fill("{x} {} { n}", &[("n", "1")]), "{x} {} { n}");
        assert_eq!(translate("zh", "common.copy", &[]), "复制");
        assert_eq!(translate("xx", "app.name", &[]), "Verre");
    }
}
