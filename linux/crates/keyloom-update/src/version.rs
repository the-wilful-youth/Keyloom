use crate::UpdateError;
use std::cmp::Ordering;

/// Semantic version (MAJOR.MINOR.PATCH, optional `-prerelease`; build metadata after `+` is ignored).
/// One or two components are padded with zeros (`1.2` = `1.2.0`); a leading `v` is accepted.
#[derive(Debug, Clone, Eq)]
pub struct SemanticVersion {
    pub major: i64,
    pub minor: i64,
    pub patch: i64,
    pub prerelease: Vec<String>,
}

/// Swift's `CharacterSet.whitespaces`: spaces and tabs, not line breaks.
fn is_swift_whitespace(c: char) -> bool {
    c.is_whitespace()
        && !matches!(
            c,
            '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
}

impl SemanticVersion {
    pub fn parse(string: &str) -> Result<Self, UpdateError> {
        let bad = || UpdateError::InvalidVersion(string.to_string());
        let mut s = string.trim_matches(is_swift_whitespace);
        s = s.strip_prefix('v').unwrap_or(s);
        s = s.split('+').next().unwrap_or("");
        let mut parts = s.splitn(2, '-');
        let core: Vec<Option<i64>> = parts
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<i64>().ok().filter(|n| *n >= 0))
            .collect();
        if !(1..=3).contains(&core.len()) || core.iter().any(Option::is_none) {
            return Err(bad());
        }
        let mut n: Vec<i64> = core.into_iter().flatten().collect();
        n.resize(3, 0);
        let prerelease: Vec<String> = match parts.next() {
            Some(p) => p.split('.').map(str::to_string).collect(),
            None => Vec::new(),
        };
        // SemVer §9: identifiers are non-empty [0-9A-Za-z-]. Also keeps "/" and ".." out of names derived from versions.
        if !prerelease
            .iter()
            .all(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        {
            return Err(bad());
        }
        Ok(SemanticVersion {
            major: n[0],
            minor: n[1],
            patch: n[2],
            prerelease,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }
}

impl std::str::FromStr for SemanticVersion {
    type Err = UpdateError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl std::fmt::Display for SemanticVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        Ok(())
    }
}

impl PartialEq for SemanticVersion {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl PartialOrd for SemanticVersion {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for SemanticVersion {
    /// SemVer 2.0 §11: a release outranks its prereleases; numeric identifiers compare numerically and sort first.
    fn cmp(&self, o: &Self) -> Ordering {
        let core = (self.major, self.minor, self.patch).cmp(&(o.major, o.minor, o.patch));
        if core != Ordering::Equal {
            return core;
        }
        match (self.prerelease.is_empty(), o.prerelease.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            _ => {}
        }
        for (x, y) in self.prerelease.iter().zip(&o.prerelease) {
            if x == y {
                continue;
            }
            return match (x.parse::<i64>(), y.parse::<i64>()) {
                (Ok(i), Ok(j)) if i != j => i.cmp(&j),
                (Ok(_), Ok(_)) => x.cmp(y), // "01" vs "1": distinct strings, numerically equal
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                _ => x.cmp(y),
            };
        }
        self.prerelease.len().cmp(&o.prerelease.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        let ordered = [
            "0.9.9",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.2",
            "1.10.0",
            "v2.0.0",
        ];
        let parsed: Vec<_> = ordered
            .iter()
            .map(|s| SemanticVersion::parse(s).unwrap())
            .collect();
        for w in parsed.windows(2) {
            assert!(w[0] < w[1], "{} < {}", w[0], w[1]);
        }
        assert_eq!(
            SemanticVersion::parse("1.2").unwrap(),
            SemanticVersion::parse("1.2.0+build.7").unwrap()
        );
        for bad in ["", "1.x", "1.2.3.4", "-1.0.0", "1.0.0-"] {
            assert_eq!(
                SemanticVersion::parse(bad),
                Err(UpdateError::InvalidVersion(bad.into()))
            );
        }
    }

    #[test]
    fn prerelease_identifiers_are_strict() {
        for bad in [
            "1.0.0-a/b",
            "1.0.0-..",
            "1.0.0-a..b",
            "1.0.0-é",
            "1.0.0-a b",
        ] {
            assert_eq!(
                SemanticVersion::parse(bad),
                Err(UpdateError::InvalidVersion(bad.into()))
            );
        }
        assert!(
            SemanticVersion::parse("1.0.0-rc-1.2")
                .unwrap()
                .is_prerelease()
        );
    }

    #[test]
    fn display_and_whitespace() {
        assert_eq!(
            SemanticVersion::parse(" v1.2-beta.1+x\t")
                .unwrap()
                .to_string(),
            "1.2.0-beta.1"
        );
        assert!(SemanticVersion::parse("1.0.0\n").is_err());
    }
}
