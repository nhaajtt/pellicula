//! Which language to talk to people in.

/// Languages the front ends speak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    /// English.
    #[default]
    En,
    /// Vietnamese.
    Vi,
}

impl Lang {
    /// `PELLICULA_LANG` (`en` or `vi`) if set, else the system's language,
    /// else English.
    #[must_use]
    pub fn detect() -> Self {
        std::env::var("PELLICULA_LANG")
            .ok()
            .and_then(|tag| Self::from_tag(&tag))
            .or_else(|| sys_locale::get_locale().and_then(|tag| Self::from_tag(&tag)))
            .unwrap_or_default()
    }

    /// The language of a tag such as `vi-VN` or `en_US.UTF-8`.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.split(['-', '_', '.']).next()?.to_ascii_lowercase();
        match primary.as_str() {
            "vi" => Some(Self::Vi),
            "en" => Some(Self::En),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_read_by_their_primary_language() {
        assert_eq!(Lang::from_tag("vi-VN"), Some(Lang::Vi));
        assert_eq!(Lang::from_tag("VI"), Some(Lang::Vi));
        assert_eq!(Lang::from_tag("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::from_tag("fr-FR"), None);
        assert_eq!(Lang::from_tag(""), None);
    }
}
