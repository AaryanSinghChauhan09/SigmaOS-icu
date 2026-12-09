//! ICU-style locale identifier model.
//!
//! Parses BCP-47-ish locale IDs (`en`, `en_US`, `zh_Hant_TW`,
//! `de@collation=phonebook`, `en-US-u-ca-gregory`), builds fallback
//! chains (most-specific → root), and exposes keyword lookup used by
//! ICU resource bundle selection.

use std::collections::BTreeMap;

/// A parsed locale identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleId {
    /// ISO-639 language code (lowercase, 2-3 letters).
    pub language: String,
    /// ISO-15924 script code (titlecase, 4 letters) if present.
    pub script: Option<String>,
    /// ISO-3166 region code (uppercase, 2 letters or 3 digits).
    pub region: Option<String>,
    /// Variant subtags (after region, before @/u extension).
    pub variants: Vec<String>,
    /// `@key=value` keywords (ICU legacy syntax).
    pub keywords: BTreeMap<String, String>,
    /// `-u-` extension keywords (BCP-47 Unicode extension).
    pub unicode_keywords: BTreeMap<String, String>,
}

impl LocaleId {
    /// Parse `en_US_POSIX`, `zh-Hant-TW`, `de@collation=phonebook`,
    /// `en-US-u-ca-gregory-nu-latn`. Returns Err on malformed input.
    pub fn parse(s: &str) -> Result<Self, LocaleError> {
        let s = s.trim();
        if s.is_empty() {
            return Err(LocaleError::Empty);
        }
        // split off @keywords first
        let (base, at_part) = match s.split_once('@') {
            Some((b, k)) => (b, Some(k)),
            None => (s, None),
        };
        // split off -u- extension
        let (base2, u_ext) = match base.find("-u-") {
            Some(i) => (&base[..i], Some(&base[i + 3..])),
            None => (base, None),
        };
        // tokenize on _ or -
        let subtags: Vec<&str> = base2.split(['_', '-']).filter(|t| !t.is_empty()).collect();
        if subtags.is_empty() {
            return Err(LocaleError::Empty);
        }
        let language = subtags[0].to_ascii_lowercase();
        if !valid_language(&language) {
            return Err(LocaleError::BadLanguage(language));
        }
        let mut script = None;
        let mut region = None;
        let mut variants = Vec::new();
        let mut idx = 1;
        // script: 4 alpha, titlecase
        if idx < subtags.len()
            && subtags[idx].len() == 4
            && subtags[idx].chars().all(|c| c.is_ascii_alphabetic())
        {
            script = Some(titlecase(subtags[idx]));
            idx += 1;
        }
        // region: 2 alpha or 3 digit
        if idx < subtags.len() && is_region(subtags[idx]) {
            region = Some(subtags[idx].to_ascii_uppercase());
            idx += 1;
        }
        // remaining are variants (5-8 alnum or 4 starting with digit)
        for &v in &subtags[idx..] {
            if !valid_variant(v) {
                return Err(LocaleError::BadVariant(v.to_string()));
            }
            variants.push(v.to_ascii_lowercase());
        }
        let mut keywords = BTreeMap::new();
        if let Some(k) = at_part {
            for pair in k.split(';') {
                if let Some((key, val)) = pair.split_once('=') {
                    keywords.insert(key.trim().to_ascii_lowercase(), val.trim().to_string());
                }
            }
        }
        let mut unicode_keywords = BTreeMap::new();
        if let Some(u) = u_ext {
            // -u- key-value pairs: ca-gregory, nu-latn, or singleton attrs
            let parts: Vec<&str> = u.split('-').collect();
            let mut i = 0;
            while i < parts.len() {
                if i + 1 < parts.len() && parts[i].len() <= 2 {
                    // key len<=2? actually BCP47 u keys are 2 alnum, values 3-8
                    unicode_keywords.insert(parts[i].to_string(), parts[i + 1].to_string());
                    i += 2;
                } else {
                    unicode_keywords.insert(parts[i].to_string(), "true".to_string());
                    i += 1;
                }
            }
        }
        Ok(Self {
            language,
            script,
            region,
            variants,
            keywords,
            unicode_keywords,
        })
    }

    /// Canonical BCP-47 form: `en-US`, `zh-Hant-TW`, `de@collation=phonebook`.
    pub fn canonical(&self) -> String {
        let mut out = self.language.clone();
        if let Some(sc) = &self.script {
            out.push('-');
            out.push_str(sc);
        }
        if let Some(r) = &self.region {
            out.push('-');
            out.push_str(r);
        }
        for v in &self.variants {
            out.push('-');
            out.push_str(v);
        }
        if !self.unicode_keywords.is_empty() {
            out.push_str("-u-");
            let mut first = true;
            for (k, v) in &self.unicode_keywords {
                if !first {
                    out.push('-');
                }
                first = false;
                out.push_str(k);
                out.push('-');
                out.push_str(v);
            }
        }
        if !self.keywords.is_empty() {
            out.push('@');
            let mut first = true;
            for (k, v) in &self.keywords {
                if !first {
                    out.push(';');
                }
                first = false;
                out.push_str(k);
                out.push('=');
                out.push_str(v);
            }
        }
        out
    }

    /// ICU fallback chain: most specific → least → root ("").
    /// e.g. zh_Hant_TW → zh_Hant → zh → ""
    pub fn fallback_chain(&self) -> Vec<LocaleId> {
        let mut chain = vec![self.clone()];
        // strip variants first
        let mut cur = self.clone();
        while !cur.variants.is_empty() {
            cur.variants.pop();
            chain.push(cur.clone());
        }
        if cur.region.is_some() {
            cur.region = None;
            chain.push(cur.clone());
        }
        if cur.script.is_some() {
            cur.script = None;
            chain.push(cur.clone());
        }
        if cur.language != "und" {
            // root
            chain.push(LocaleId {
                language: "und".to_string(),
                script: None,
                region: None,
                variants: vec![],
                keywords: BTreeMap::new(),
                unicode_keywords: BTreeMap::new(),
            });
        }
        chain
    }

    /// Resolve a keyword: unicode_keywords first, then @keywords.
    pub fn keyword(&self, key: &str) -> Option<&str> {
        let key = key.to_ascii_lowercase();
        self.unicode_keywords
            .get(&key)
            .or_else(|| self.keywords.get(&key))
            .map(|s| s.as_str())
    }

    /// Likely subtags-lite: guess script/region for a bare language.
    /// Small built-in table for common languages.
    pub fn likely_region(&self) -> Option<&'static str> {
        if self.region.is_some() {
            return None;
        }
        Some(match self.language.as_str() {
            "en" => "US",
            "de" => "DE",
            "fr" => "FR",
            "ja" => "JP",
            "zh" => "CN",
            "es" => "ES",
            "pt" => "BR",
            "ru" => "RU",
            "ar" => "EG",
            "hi" => "IN",
            "ko" => "KR",
            "it" => "IT",
            _ => return None,
        })
    }

    pub fn likely_script(&self) -> Option<&'static str> {
        if self.script.is_some() {
            return None;
        }
        Some(match self.language.as_str() {
            "zh" => "Hans",
            "ja" => "Jpan",
            "ko" => "Kore",
            "ru" => "Cyrl",
            "ar" => "Arab",
            "hi" => "Deva",
            "he" => "Hebr",
            _ => return None,
        })
    }
}

fn titlecase(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn valid_language(l: &str) -> bool {
    (2..=3).contains(&l.len())
        && l.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && l.chars()
            .next()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false)
}

fn is_region(s: &str) -> bool {
    (s.len() == 2 && s.chars().all(|c| c.is_ascii_alphabetic()))
        || (s.len() == 3 && s.chars().all(|c| c.is_ascii_digit()))
}

fn valid_variant(v: &str) -> bool {
    let alnum = v.chars().all(|c| c.is_ascii_alphanumeric());
    if !alnum {
        return false;
    }
    (5..=8).contains(&v.len())
        || (v.len() == 4
            && v.chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false))
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocaleError {
    Empty,
    BadLanguage(String),
    BadVariant(String),
}

/// Resource-bundle style lookup: walk fallback chain, first hit wins.
pub fn lookup_chain<'a, T>(chain: &[LocaleId], bundles: &'a BTreeMap<String, T>) -> Option<&'a T> {
    for loc in chain {
        // try canonical forms: with keywords stripped for base lookup
        let base = LocaleId {
            keywords: BTreeMap::new(),
            unicode_keywords: BTreeMap::new(),
            ..loc.clone()
        };
        let canon = base.canonical();
        if let Some(v) = bundles.get(&canon) {
            return Some(v);
        }
        // also try language-only
        if let Some(v) = bundles.get(&loc.language) {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic() {
        let l = LocaleId::parse("en_US").unwrap();
        assert_eq!(l.language, "en");
        assert_eq!(l.region.as_deref(), Some("US"));
        assert_eq!(l.canonical(), "en-US");
    }

    #[test]
    fn parses_script_region_variants() {
        let l = LocaleId::parse("zh_Hant_TW").unwrap();
        assert_eq!(l.script.as_deref(), Some("Hant"));
        assert_eq!(l.region.as_deref(), Some("TW"));
        let l2 = LocaleId::parse("de-DE-1996").unwrap();
        assert_eq!(l2.variants, vec!["1996".to_string()]);
        assert_eq!(l2.canonical(), "de-DE-1996");
    }

    #[test]
    fn parses_keywords() {
        let l = LocaleId::parse("de@collation=phonebook;currency=EUR").unwrap();
        assert_eq!(l.keyword("collation"), Some("phonebook"));
        assert_eq!(l.keyword("currency"), Some("EUR"));
        let l2 = LocaleId::parse("en-US-u-ca-gregory-nu-latn").unwrap();
        assert_eq!(l2.keyword("ca"), Some("gregory"));
        assert_eq!(l2.keyword("nu"), Some("latn"));
        assert!(l2.canonical().contains("-u-ca-gregory"));
    }

    #[test]
    fn fallback_chain_order() {
        let l = LocaleId::parse("zh_Hant_TW").unwrap();
        let chain = l.fallback_chain();
        let cans: Vec<String> = chain.iter().map(|c| c.canonical()).collect();
        assert_eq!(cans, vec!["zh-Hant-TW", "zh-Hant", "zh", "und"]);
    }

    #[test]
    fn rejects_bad() {
        assert!(matches!(LocaleId::parse(""), Err(LocaleError::Empty)));
        assert!(matches!(
            LocaleId::parse("1abc"),
            Err(LocaleError::BadLanguage(_))
        ));
        assert!(LocaleId::parse("en_US_toolongvariant9").is_err());
    }

    #[test]
    fn likely_subtags() {
        let l = LocaleId::parse("zh").unwrap();
        assert_eq!(l.likely_script(), Some("Hans"));
        assert_eq!(l.likely_region(), Some("CN"));
        let l2 = LocaleId::parse("en_GB").unwrap();
        assert!(l2.likely_region().is_none());
    }

    #[test]
    fn bundle_lookup_walks_chain() {
        let mut bundles = BTreeMap::new();
        bundles.insert("zh".to_string(), "zh-data");
        bundles.insert("en".to_string(), "en-data");
        let l = LocaleId::parse("zh_Hant_TW").unwrap();
        let chain = l.fallback_chain();
        // zh-Hant-TW → zh-Hant → zh hit
        assert_eq!(lookup_chain(&chain, &bundles), Some(&"zh-data"));
        let l2 = LocaleId::parse("fr_CA").unwrap();
        assert_eq!(lookup_chain(&l2.fallback_chain(), &bundles), None);
    }
}
