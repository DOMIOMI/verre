//! What settings fields take, ported from `apps/web/src/components/settings`: `NumberField.tsx`
//! and `voiceChecks.ts`.

/// The whole number `text` stands for, kept within the bounds; `None` when it names no number.
pub fn bounded_number(text: &str, min: u32, max: u32) -> Option<u32> {
    let number: f64 = text.trim().parse().ok()?;
    number
        .is_finite()
        .then(|| number.round().clamp(min.into(), max.into()) as u32)
}

/// Whether the core takes `value` as a voice endpoint. Empty clears the setting.
pub fn is_endpoint_url(value: &str) -> bool {
    let text = value.trim();
    if text.is_empty() {
        return true;
    }
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') || authority.chars().any(char::is_whitespace) {
        return false;
    }
    // A bracketed address holds colons of its own.
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (authority, None),
    };
    !host.is_empty() && port.is_none_or(|port| port.is_empty() || port.parse::<u16>().is_ok())
}

/// Numbers of the "heard = written" lines with nothing on one side, split where the core splits:
/// at the first `=` that is not escaped.
pub fn one_sided_term_lines(text: &str) -> Vec<usize> {
    text.split('\n')
        .enumerate()
        .filter_map(|(index, raw)| {
            let line = raw.trim();
            let at = line
                .match_indices('=')
                .find(|(at, _)| !line[..*at].ends_with('\\'))
                .map(|(at, _)| at)
                .or_else(|| line.find('='))?;
            let whole = !line[..at].trim().is_empty() && !line[at + 1..].trim().is_empty();
            (!whole).then_some(index + 1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_what_was_typed_and_rejects_text_that_names_no_number() {
        assert_eq!(bounded_number("3650", 1, 3650), Some(3650));
        assert_eq!(bounded_number("99999", 1, 3650), Some(3650));
        assert_eq!(bounded_number("9999999999", 0, 525_600), Some(525_600));
        assert_eq!(bounded_number("-4", 0, 100), Some(0));
        assert_eq!(bounded_number("7.6", 1, 100), Some(8));
        assert_eq!(bounded_number(" ", 0, 100), None);
        assert_eq!(bounded_number("1e", 0, 100), None);
        assert_eq!(bounded_number("inf", 0, 100), None);
    }

    #[test]
    fn accepts_only_addresses_the_core_can_save() {
        assert!(is_endpoint_url(""));
        assert!(is_endpoint_url(
            "http://127.0.0.1:8080/v1/audio/transcriptions"
        ));
        assert!(is_endpoint_url("https://[::1]:8080/v1"));
        for bad in [
            "localhost:8080",
            "127.0.0.1",
            "ftp://host/x",
            "http://user:key@host/",
            "http://",
            "http://host:port/",
        ] {
            assert!(!is_endpoint_url(bad), "{bad}");
        }
    }

    #[test]
    fn finds_replacement_lines_with_an_empty_side() {
        let text = "Tailscale\nclaude = Claude\nheard =\n= written\na\\=b = c";
        assert_eq!(one_sided_term_lines(text), [3, 4]);
    }
}
