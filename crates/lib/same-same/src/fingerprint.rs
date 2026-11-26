//! The fingerprinter: fingerprints of a text's meaning, a normalised text or
//! a text's bytes, their text form, and the plain hash of a text's bytes.

use std::{
    fmt::{self, Write as _},
    str::FromStr,
};

use crate::{
    Named, NamedSet, NormaliserId, Rules, Verdict,
    bytes::Prepared,
    cache::{Entry, Meaning},
    canonical::{self, Canonical},
};

/// The scheme of the text form, which names the canonical encoding.
const SCHEME: &str = "ss1";

// sokf:begin fingerprint
/// The fingerprint of one text: its method, its value of 128 bits, and the
/// arrangement of 64 bits of each named thing that the text holds, kept
/// apart. Its text form is one line of ASCII, such as
/// `ss1:json.1:00112233445566778899aabbccddeeff:key-order=0011223344556677`.
/// The text form of a later release can hold the arrangement of a named
/// thing that this release doesn't know, which the fingerprint keeps.
/// Two fingerprints that `compare` answers `Same` for can differ as values
/// and in their text forms, as a range's and that of its lines as a
/// fragment differ in `region-indent`, so a tool groups copies by `compare`,
/// or by `value`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    method: Box<str>,
    kind: MethodKind,
    value: [u8; 16],
    // sokf-implements: CMP-12_AC-3
    /// By the index of each named thing in `Named`.
    arrangements: [Option<[u8; 8]>; Named::COUNT],
    /// The arrangements of named things that this release doesn't know, by
    /// their stable names, in the order of the text form.
    unknown: Vec<(Box<str>, [u8; 8])>,
}

impl Fingerprint {
    /// The verdict of two fingerprints, which vouches for what the verdict
    /// of `compare` vouches for by their method where both are of one
    /// method:
    ///
    /// - `Same` for equal values and equal arrangements, and `SameApartFrom`
    ///   the named things whose arrangements differ for equal values, where
    ///   both are of one kind of method, by meaning, through a normaliser of
    ///   one name, or by bytes, whatever their rules, or their normaliser's
    ///   version or settings. Across rules, `Same` vouches only that the two
    ///   readings gave equal values.
    /// - `Different` for different values by the same rules, or through the
    ///   same normaliser, version and settings.
    /// - `Unknown` for different values by other rules, through another
    ///   version or settings of the normaliser, or by bytes, for two kinds of
    ///   method, and for equal values whose arrangements of a named thing
    ///   that this release doesn't know differ; `why_unknown` says which.
    ///
    /// The arrangement of `region-indent`, which only the fingerprint of a
    /// range of a whole file holds, counts only where both hold one, so a
    /// range's fingerprint compares `Same` with that of its lines as a
    /// fragment.
    pub fn compare(&self, other: &Fingerprint) -> Verdict {
        self.verdict(other).unwrap_or(Verdict::Unknown)
    }

    /// Why `compare` answers `Unknown` for the two fingerprints, or none
    /// where it answers anything else.
    pub fn why_unknown(&self, other: &Fingerprint) -> Option<WhyUnknown> {
        // sokf-implements: CMP-12_AC-24
        // sokf-implements: CMP_P-9
        self.verdict(other).err()
    }

    /// The value of 128 bits, as the text form writes it in 32 hexadecimal
    /// digits.
    pub fn value(&self) -> [u8; 16] {
        // sokf-implements: CMP-12_AC-17
        self.value
    }

    /// One value, with the named things of `fold` folded in: two texts that
    /// differ only in them have equal folded values. The arrangement of
    /// `region-indent` stays beside the value unless the fold holds it.
    pub fn folded(&self, fold: NamedSet) -> FoldedFingerprint {
        // sokf-implements: CMP-12_AC-9
        // sokf-implements: CMP-12_AC-28
        // Each arrangement outside the fold that the text holds, by its
        // name, so that a release that knows more named things folds a
        // fingerprint without them to the same value. That of
        // `region-indent` counts only where both hold one, which one value
        // can't say, so it stays beside the value.
        let region = NamedSet::of(Named::RegionIndent);
        let mut parts = Vec::new();
        for (name, arrangement) in self.arrangements_outside(fold.union(region)) {
            parts.extend_from_slice(&(name.len() as u64).to_le_bytes());
            parts.extend_from_slice(name.as_bytes());
            parts.extend_from_slice(&arrangement);
        }
        FoldedFingerprint {
            method: self.method.clone(),
            kind: self.kind.clone(),
            fold,
            unknown_fold: Vec::new(),
            value: value(hash("folded", &[&self.value, &parts])),
            region: if fold.contains(Named::RegionIndent) {
                None
            } else {
                self.arrangements[Named::RegionIndent.index()]
            },
            unknown: Vec::new(),
        }
    }

    /// The method as the text form writes it: the tag of the rules, the
    /// normaliser's name, version and a hash of its settings, or `bytes`.
    pub fn method(&self) -> &str {
        &self.method
    }
}

/// Why two fingerprints, or two folded fingerprints, compare `Unknown`, as
/// plain data for each tool to word.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhyUnknown {
    /// Two kinds of method, by meaning, through a normaliser or by bytes, or
    /// two normalisers of other names, whose values vouch for other things.
    Methods,
    /// Two values by meaning under other rules, such as `json.1` and
    /// `json.2`, or Markdown with other fence formats.
    Rules,
    /// Two values through one normaliser of other versions or settings.
    Normaliser,
    /// Two values by bytes, which vouch for nothing of the meaning.
    Bytes,
    /// Equal values whose arrangements differ in a named thing that this
    /// release doesn't know, from the text form of a later release.
    LaterNamed,
    /// Two folded fingerprints of other folds.
    Folds,
}

/// A fingerprint with some of its named things folded into its value, such
/// as `ss1:json.1:fold=key-order+comment-place:7e6d5c4b3a291807f6e5d4c3b2a19080`.
/// The arrangement of `region-indent` of a range of a whole file stays beside
/// the value unless the fold holds it, such as
/// `ss1:yaml.2:fold=key-order:7e6d5c4b3a291807f6e5d4c3b2a19080:region-indent=0011223344556677`,
/// so a range's folded fingerprint and that of its lines as a fragment
/// compare `Same` and have one value, but differ as values of this type and
/// in their text forms.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FoldedFingerprint {
    method: Box<str>,
    kind: MethodKind,
    fold: NamedSet,
    /// The named things of the fold that this release doesn't know, by
    /// their stable names, from the text form of a later release.
    unknown_fold: Vec<Box<str>>,
    value: [u8; 16],
    /// The arrangement of `region-indent`, beside the value.
    region: Option<[u8; 8]>,
    /// The arrangements beside the value of named things that this release
    /// doesn't know, by their stable names, from the text form of a later
    /// release.
    unknown: Vec<(Box<str>, [u8; 8])>,
}

impl FoldedFingerprint {
    /// The verdict of two folded fingerprints, as two fingerprints whose
    /// arrangements are those kept beside the values compare: `Same`,
    /// `SameApartFrom` with `region-indent`, `Different` or `Unknown`, and
    /// `Unknown` for two different folds.
    pub fn compare(&self, other: &FoldedFingerprint) -> Verdict {
        self.verdict(other).unwrap_or(Verdict::Unknown)
    }

    /// Why `compare` answers `Unknown` for the two folded fingerprints, or
    /// none where it answers anything else.
    pub fn why_unknown(&self, other: &FoldedFingerprint) -> Option<WhyUnknown> {
        self.verdict(other).err()
    }

    /// The value of 128 bits with the named things of the fold folded in,
    /// as the text form writes it in 32 hexadecimal digits.
    pub fn value(&self) -> [u8; 16] {
        self.value
    }

    /// The method, as `Fingerprint::method` gives it.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The named things that the value folds in, of those that this release
    /// knows.
    pub fn fold(&self) -> NamedSet {
        self.fold
    }
}

/// A text that is no fingerprint's text form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FingerprintError {
    why: &'static str,
}
// sokf:end fingerprint

// sokf:begin plain-hash
impl Fingerprint {
    /// The plain hash of a text's bytes: the fingerprint by the method
    /// `bytes` of the bytes after the rules for bytes, with where each CRLF
    /// stood and the byte order mark kept as arrangements, such as
    /// `ss1:bytes:0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f:line-endings=3c1f0e9a7d2b4c6e`.
    pub fn of_bytes(bytes: &[u8]) -> Fingerprint {
        Fingerprint::by_bytes(&Prepared::new(bytes))
    }
}
// sokf:end plain-hash

impl Fingerprint {
    /// The verdict of two fingerprints, or why it is `Unknown`, which
    /// `compare` and `why_unknown` both read.
    fn verdict(&self, other: &Fingerprint) -> Result<Verdict, WhyUnknown> {
        // sokf-implements: CMP-12_AC-8
        // sokf-implements: CMP-12_AC-18
        if self.kind != other.kind {
            return Err(WhyUnknown::Methods);
        }
        // sokf-implements: CMP-12_AC-4
        // sokf-implements: CMP-12_AC-5
        // sokf-implements: CMP-12_AC-16
        // sokf-implements: CMP-12_AC-22
        if self.value == other.value {
            if self.unknown != other.unknown {
                return Err(WhyUnknown::LaterNamed);
            }
            let differ = Named::ALL
                .iter()
                .copied()
                .filter(|named| {
                    named.differ(
                        self.arrangements[named.index()].as_ref(),
                        other.arrangements[named.index()].as_ref(),
                    )
                })
                .collect();
            return Ok(Verdict::same_apart_from(differ));
        }
        self.kind.different(&self.method, &other.method)
    }
}

impl FoldedFingerprint {
    /// The verdict of two folded fingerprints, or why it is `Unknown`.
    fn verdict(&self, other: &FoldedFingerprint) -> Result<Verdict, WhyUnknown> {
        // sokf-implements: CMP-12_AC-15
        // sokf-implements: CMP-12_AC-23
        if self.fold != other.fold || self.unknown_fold != other.unknown_fold {
            return Err(WhyUnknown::Folds);
        }
        if self.kind != other.kind {
            return Err(WhyUnknown::Methods);
        }
        // sokf-implements: CMP-12_AC-14
        if self.value == other.value {
            if self.unknown != other.unknown {
                return Err(WhyUnknown::LaterNamed);
            }
            let region = Named::RegionIndent;
            if region.differ(self.region.as_ref(), other.region.as_ref()) {
                return Ok(Verdict::SameApartFrom(NamedSet::of(region)));
            }
            return Ok(Verdict::Same);
        }
        self.kind.different(&self.method, &other.method)
    }
}

/// The kind of a method: fingerprints of one kind compare by their values.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum MethodKind {
    Meaning,
    /// A normaliser, by its name as the text form writes it.
    Normaliser(Box<str>),
    Bytes,
}

impl MethodKind {
    /// The verdict of two different values of this kind of method, or why
    /// it is `Unknown`.
    fn different(&self, method: &str, other: &str) -> Result<Verdict, WhyUnknown> {
        match self {
            // sokf-implements: CMP-12_AC-6
            MethodKind::Meaning | MethodKind::Normaliser(_) if method == other => {
                Ok(Verdict::Different)
            }
            // sokf-implements: CMP-12_AC-7
            // sokf-implements: CMP-12_AC-19
            MethodKind::Meaning => Err(WhyUnknown::Rules),
            // sokf-implements: CMP-12_AC-20
            MethodKind::Normaliser(_) => Err(WhyUnknown::Normaliser),
            // sokf-implements: CMP-12_AC-8
            // sokf-implements: CMP-12_AC-21
            MethodKind::Bytes => Err(WhyUnknown::Bytes),
        }
    }
}

// sokf-implements: CMP-12_AC-1
impl Fingerprint {
    // sokf-implements: CMP-12_AC-2
    // sokf-implements: CMP-17_AC-2
    /// The fingerprint by meaning of a canonical form, by `rules`. The value
    /// covers the format, not the version of its rules.
    pub(crate) fn by_meaning(rules: &Rules, canonical: &Canonical) -> Fingerprint {
        let value = value(hash(
            "meaning",
            &[rules.format().tag().as_bytes(), &canonical.core],
        ));
        Fingerprint::new(
            rules.tag(),
            MethodKind::Meaning,
            value,
            &canonical.arrangements,
        )
    }

    // sokf-implements: CMP-13_AC-1
    // sokf-implements: CMP-13_AC-2
    // sokf-implements: CMP-13_AC-3
    /// The plain hash of a prepared text.
    pub(crate) fn by_bytes(prepared: &Prepared<'_>) -> Fingerprint {
        let canonical = Canonical::of_bytes(prepared);
        let value = value(hash("bytes", &[&canonical.core]));
        Fingerprint::new(
            "bytes".to_owned(),
            MethodKind::Bytes,
            value,
            &canonical.arrangements,
        )
    }

    /// The fingerprint of a text that a normaliser normalised, with the
    /// arrangements of the rules for bytes of the text that it read.
    pub(crate) fn by_normaliser(
        id: &NormaliserId,
        normalised: &str,
        prepared: &Prepared<'_>,
    ) -> Fingerprint {
        Fingerprint::of_normalised(id, Fingerprint::normalised_value(normalised), prepared)
    }

    /// The value of a text that a normaliser normalised, which the cache
    /// keeps.
    pub(crate) fn normalised_value(normalised: &str) -> [u8; 16] {
        value(hash("normalised", &[normalised.as_bytes()]))
    }

    /// The fingerprint through a normaliser of the value of a normalised
    /// text, with the arrangements of the rules for bytes of the text that it
    /// read.
    pub(crate) fn of_normalised(
        id: &NormaliserId,
        value: [u8; 16],
        prepared: &Prepared<'_>,
    ) -> Fingerprint {
        let canonical = Canonical::of_bytes(prepared);
        // sokf-implements: NORM_P-4
        Fingerprint::new(
            normaliser_method(id),
            MethodKind::Normaliser(encode(last_component(&id.name)).into()),
            value,
            &canonical.arrangements,
        )
    }

    /// The fingerprint by meaning of an entry of the cache: its value and
    /// the arrangements of the named things other than line endings, the
    /// byte order mark and `region-indent`, which the prepared text gives.
    pub(crate) fn from_entry(
        rules: &Rules,
        (value, arrangements): Meaning,
        prepared: &Prepared<'_>,
    ) -> Fingerprint {
        let mut fingerprint = Fingerprint {
            method: rules.tag().into(),
            kind: MethodKind::Meaning,
            value,
            arrangements,
            unknown: Vec::new(),
        };
        let bytes = Canonical::of_bytes(prepared);
        for named in [Named::LineEndings, Named::ByteOrderMark] {
            fingerprint.arrangements[named.index()] =
                arrangement(named, bytes.arrangements[named.index()].as_deref());
        }
        let region = canonical::region_indent(rules.named(), prepared);
        fingerprint.arrangements[Named::RegionIndent.index()] =
            arrangement(Named::RegionIndent, region.as_deref());
        fingerprint
    }

    /// The entry of the cache of a fingerprint by meaning by `rules`, without
    /// the arrangements that the comparer gives again from the text.
    pub(crate) fn entry(&self, rules: &Rules) -> Entry {
        let mut arrangements = self.arrangements;
        for named in [
            Named::LineEndings,
            Named::ByteOrderMark,
            Named::RegionIndent,
        ] {
            arrangements[named.index()] = None;
        }
        Entry::Meaning {
            format: rules.format(),
            rules: rules.version(),
            value: self.value,
            arrangements,
        }
    }

    /// Each arrangement outside a fold that the fingerprint holds, by the
    /// stable name of its named thing, in the order of the text form.
    fn arrangements_outside(&self, fold: NamedSet) -> impl Iterator<Item = (&str, [u8; 8])> {
        let known = Named::ALL
            .iter()
            .filter(move |named| !fold.contains(**named))
            .filter_map(|named| {
                self.arrangements[named.index()].map(|arrangement| (named.name(), arrangement))
            });
        known.chain(
            self.unknown
                .iter()
                .map(|(name, arrangement)| (&**name, *arrangement)),
        )
    }

    fn new(
        method: String,
        kind: MethodKind,
        value: [u8; 16],
        arrangements: &[Option<Vec<u8>>; Named::COUNT],
    ) -> Fingerprint {
        let mut fingerprint = Fingerprint {
            method: method.into(),
            kind,
            value,
            arrangements: [None; Named::COUNT],
            unknown: Vec::new(),
        };
        for named in Named::ALL.iter().copied() {
            fingerprint.arrangements[named.index()] =
                arrangement(named, arrangements[named.index()].as_deref());
        }
        fingerprint
    }
}

/// The method of a fingerprint through a normaliser, which is the text of
/// its identity: `n:`, the last component of its name and `@` and its
/// version, each encoded, and `#` with 32 bits of the hash of its settings.
pub(crate) fn normaliser_method(id: &NormaliserId) -> String {
    let mut method = format!("n:{}", encode(last_component(&id.name)));
    if let Some(version) = &id.version {
        method.push('@');
        method.push_str(&encode(version));
    }
    if let Some(settings) = &id.settings {
        let settings = hash("settings", &[settings.as_bytes()]);
        method.push('#');
        method.push_str(&hex(&settings.as_bytes()[..4]));
    }
    method
}

/// 64 bits of BLAKE3 of the arrangement of a named thing.
fn arrangement(named: Named, encoding: Option<&[u8]>) -> Option<[u8; 8]> {
    encoding.map(|encoding| {
        let hash = hash("arrangement", &[named.name().as_bytes(), encoding]);
        let mut arrangement = [0; 8];
        arrangement.copy_from_slice(&hash.as_bytes()[..8]);
        arrangement
    })
}

/// BLAKE3 of a domain of the library's own and of each part with its length
/// before it.
fn hash(domain: &str, parts: &[&[u8]]) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    for part in std::iter::once(&format!("same-same {SCHEME} {domain}").as_bytes()).chain(parts) {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize()
}

/// The first 128 bits of a hash.
fn value(hash: blake3::Hash) -> [u8; 16] {
    let mut value = [0; 16];
    value.copy_from_slice(&hash.as_bytes()[..16]);
    value
}

/// The last component of a name that holds text, so that the text form
/// holds no path, or `-` for a name of no text.
fn last_component(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .find(|component| !component.is_empty())
        .unwrap_or("-")
}

/// Whether a byte stands for itself in the text form of a normaliser.
fn unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

/// A text with each byte that isn't unreserved as `%` and two capital
/// hexadecimal digits.
fn encode(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if unreserved(byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

// sokf-implements: CMP-12_AC-10
// sokf-implements: CMP-12_AC-11
// sokf-implements: CMP-12_AC-13
impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SCHEME}:{}:{}", self.method, hex(&self.value))?;
        for (name, arrangement) in self.arrangements_outside(NamedSet::new()) {
            write!(f, ":{name}={}", hex(&arrangement))?;
        }
        Ok(())
    }
}

impl fmt::Display for FoldedFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let known = self.fold.iter().map(|named| -> &str { named.name() });
        let fold: Vec<&str> = known
            .chain(self.unknown_fold.iter().map(|name| &**name))
            .collect();
        write!(
            f,
            "{SCHEME}:{}:fold={}:{}",
            self.method,
            fold.join("+"),
            hex(&self.value)
        )?;
        if let Some(region) = &self.region {
            write!(f, ":{}={}", Named::RegionIndent.name(), hex(region))?;
        }
        for (name, arrangement) in &self.unknown {
            write!(f, ":{name}={}", hex(arrangement))?;
        }
        Ok(())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Fingerprint")
            .field(&self.to_string())
            .finish()
    }
}

impl fmt::Debug for FoldedFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FoldedFingerprint")
            .field(&self.to_string())
            .finish()
    }
}

impl fmt::Display for FingerprintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a fingerprint's text form: {}", self.why)
    }
}

impl std::error::Error for FingerprintError {}

// sokf-implements: CMP-12_AC-12
impl FromStr for Fingerprint {
    type Err = FingerprintError;

    fn from_str(text: &str) -> Result<Fingerprint, FingerprintError> {
        let (method, kind, rest) = parse::method(text)?;
        let mut fields = rest.split(':');
        let value = parse::value(fields.next().unwrap_or_default())?;
        let mut arrangements = [None; Named::COUNT];
        let mut unknown: Vec<(Box<str>, [u8; 8])> = Vec::new();
        let mut names = parse::Names::default();
        for field in fields {
            let (name, arrangement) = field
                .split_once('=')
                .ok_or(error("an arrangement without `=`"))?;
            let arrangement = parse::arrangement(arrangement)?;
            match names.next(name)? {
                Some(named) => arrangements[named.index()] = Some(arrangement),
                None => unknown.push((name.into(), arrangement)),
            }
        }
        Ok(Fingerprint {
            method: method.into(),
            kind,
            value,
            arrangements,
            unknown,
        })
    }
}

impl FromStr for FoldedFingerprint {
    type Err = FingerprintError;

    fn from_str(text: &str) -> Result<FoldedFingerprint, FingerprintError> {
        let (method, kind, rest) = parse::method(text)?;
        let (fold, value) = rest.split_once(':').ok_or(error("no value"))?;
        let fold = fold.strip_prefix("fold=").ok_or(error("no fold"))?;
        let mut set = NamedSet::new();
        let mut unknown_fold: Vec<Box<str>> = Vec::new();
        let mut names = parse::Names::default();
        for name in fold.split('+').filter(|_| !fold.is_empty()) {
            match names.next(name)? {
                Some(named) => set.insert(named),
                None => unknown_fold.push(name.into()),
            }
        }
        let mut fields = value.split(':');
        let value = parse::value(fields.next().unwrap_or_default())?;
        // The arrangements beside the value: `region-indent`, and those of
        // named things that this release doesn't know, after it.
        let mut region = None;
        let mut unknown: Vec<(Box<str>, [u8; 8])> = Vec::new();
        let mut names = parse::Names::default();
        for field in fields {
            let (name, arrangement) = field
                .split_once('=')
                .ok_or(error("an arrangement without `=`"))?;
            let arrangement = parse::arrangement(arrangement)?;
            match names.next(name)? {
                Some(Named::RegionIndent) if !set.contains(Named::RegionIndent) => {
                    region = Some(arrangement);
                }
                Some(_) => return Err(error("an arrangement that the value folds in")),
                None if unknown_fold.iter().any(|folded| **folded == *name) => {
                    return Err(error("an arrangement that the value folds in"));
                }
                None => unknown.push((name.into(), arrangement)),
            }
        }
        Ok(FoldedFingerprint {
            method: method.into(),
            kind,
            fold: set,
            unknown_fold,
            value,
            region,
            unknown,
        })
    }
}

fn error(why: &'static str) -> FingerprintError {
    FingerprintError { why }
}

mod parse;

#[cfg(test)]
mod tests;
