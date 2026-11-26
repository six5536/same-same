//! The named things: the differences that the library sets aside and
//! reports, each by a stable name.

use std::fmt;

// sokf:begin named
/// A difference that the library sets aside and reports by name, so that a
/// tool decides whether it counts as an edit. A minor release can add a
/// named thing, after the others in the order of the type.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Named {
    /// The order of the keys of a mapping.
    KeyOrder,
    /// Where a comment stands, its text unchanged.
    CommentPlace,
    /// The order of the names in an import or an export list, and of
    /// adjacent imports.
    ImportOrder,
    /// Where a CRLF stands.
    LineEndings,
    /// Whether a UTF-8 byte order mark starts the text.
    ByteOrderMark,
    /// The order of the class names of a `class` or `className` attribute.
    ClassOrder,
    /// How a reader of YAML 1.1 takes a value that YAML 1.2 reads as the
    /// same, such as a plain `no`, which YAML 1.1 reads as a boolean.
    Yaml11Value,
    /// The indentation that all the lines of a range of a whole file share,
    /// where it can carry meaning, such as a block of YAML re-nested under
    /// another key by re-indenting it. Only two ranges report it: against a
    /// fragment or a whole text, the indentation is layout.
    RegionIndent,
}

impl Named {
    /// Every named thing, in the order of the type.
    pub const ALL: &'static [Named] = &[
        Named::KeyOrder,
        Named::CommentPlace,
        Named::ImportOrder,
        Named::LineEndings,
        Named::ByteOrderMark,
        Named::ClassOrder,
        Named::Yaml11Value,
        Named::RegionIndent,
    ];

    /// The stable name, such as `key-order`.
    pub fn name(self) -> &'static str {
        // sokf-implements: CMP-7_AC-1
        match self {
            Named::KeyOrder => "key-order",
            Named::CommentPlace => "comment-place",
            Named::ImportOrder => "import-order",
            Named::LineEndings => "line-endings",
            Named::ByteOrderMark => "byte-order-mark",
            Named::ClassOrder => "class-order",
            Named::Yaml11Value => "yaml11-value",
            Named::RegionIndent => "region-indent",
        }
    }

    /// The named thing of a stable name, or none for any other text.
    pub fn from_name(name: &str) -> Option<Named> {
        // sokf-implements: CMP-7_AC-2
        Named::ALL
            .iter()
            .copied()
            .find(|named| named.name() == name)
    }
}

/// A set of named things.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct NamedSet(u32);

impl NamedSet {
    /// The empty set.
    pub const fn new() -> NamedSet {
        NamedSet(0)
    }

    /// The set of one named thing.
    pub const fn of(named: Named) -> NamedSet {
        NamedSet(named.bit())
    }

    /// Adds a named thing.
    pub fn insert(&mut self, named: Named) {
        self.0 |= named.bit();
    }

    /// Whether the set holds a named thing.
    pub const fn contains(self, named: Named) -> bool {
        self.0 & named.bit() != 0
    }

    /// Whether the set holds no named thing.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The number of named things in the set.
    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    /// The named things of both sets.
    #[must_use]
    pub const fn union(self, other: NamedSet) -> NamedSet {
        NamedSet(self.0 | other.0)
    }

    /// Whether every named thing of this set is in `other`.
    pub const fn is_subset(self, other: NamedSet) -> bool {
        self.0 & !other.0 == 0
    }

    /// The named things of the set, in the order of `Named`.
    pub fn iter(self) -> impl Iterator<Item = Named> {
        Named::ALL
            .iter()
            .copied()
            .filter(move |named| self.contains(*named))
    }
}
// sokf:end named

impl Named {
    /// The number of named things, which the arrays indexed by a named thing
    /// hold.
    pub(crate) const COUNT: usize = Named::ALL.len();

    /// The bit of the named thing in a `NamedSet`, in the order of the type.
    const fn bit(self) -> u32 {
        1 << self as u32
    }

    /// The index of the named thing in the order of the type.
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    // sokf-implements: CMP-11_AC-15
    // sokf-implements: CMP-12_AC-27
    /// Whether two arrangements of the named thing differ: for
    /// `region-indent`, which only a range of a whole file holds, only where
    /// both hold one, so that a range against a fragment of its lines reads
    /// as the same.
    pub(crate) fn differ<T: PartialEq>(self, a: Option<&T>, b: Option<&T>) -> bool {
        match self {
            Named::RegionIndent => a.is_some() && b.is_some() && a != b,
            _ => a != b,
        }
    }
}

impl fmt::Debug for NamedSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl From<Named> for NamedSet {
    fn from(named: Named) -> NamedSet {
        NamedSet::of(named)
    }
}

impl FromIterator<Named> for NamedSet {
    fn from_iter<I: IntoIterator<Item = Named>>(iter: I) -> NamedSet {
        let mut set = NamedSet::new();
        set.extend(iter);
        set
    }
}

impl Extend<Named> for NamedSet {
    fn extend<I: IntoIterator<Item = Named>>(&mut self, iter: I) {
        for named in iter {
            self.insert(named);
        }
    }
}
