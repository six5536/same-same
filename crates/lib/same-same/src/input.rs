//! One side of a comparison: a file on disk or bytes in memory.

use std::{
    borrow::Cow,
    fmt, fs, io,
    ops::Range,
    path::{Path, PathBuf},
};

use crate::{
    Format,
    bytes::{self, Region},
};

// sokf:begin input
/// One side of a comparison: the bytes of a file on disk or bytes in memory,
/// each with the name that chooses its format.
#[derive(Clone)]
pub struct Input<'a> {
    bytes: Cow<'a, [u8]>,
    name: Cow<'a, str>,
    mark: Mark,
    format: Option<Format>,
    lines: Option<Range<u32>>,
    /// Where the region of `lines` lies in the bytes.
    region: Option<Region>,
}

impl<'a> Input<'a> {
    /// The bytes of a file on disk, which it reads now; its name is the path
    /// as given. It alone fails, where the file doesn't read.
    pub fn path(path: &'a Path) -> Result<Self, ReadError> {
        // sokf-implements: CMP-1_AC-5
        // sokf-implements: CMP-1_AC-6
        let bytes = fs::read(path).map_err(|error| ReadError::new(path.to_path_buf(), error))?;
        Ok(Input::new(Cow::Owned(bytes), path.to_string_lossy()))
    }

    /// Bytes in memory, with the name of the file that they stand for.
    pub fn bytes(bytes: &'a [u8], name: &'a str) -> Self {
        Input::new(Cow::Borrowed(bytes), Cow::Borrowed(name))
    }

    /// The same input under another name.
    #[must_use]
    pub fn named(mut self, name: &'a str) -> Self {
        self.name = Cow::Borrowed(name);
        self
    }

    /// Marks the text as a fragment, a part cut from a larger file, whose
    /// shared indentation is its container's: the library reads it without
    /// the indentation that all its lines share, unless it holds a NUL byte,
    /// as a whole document of its format without front matter. That
    /// indentation is layout, also against a range of `lines`, so the code
    /// of a fence, which a formatter moves to the left edge, compares as the
    /// same as the range of its source in any indentation.
    #[must_use]
    pub fn fragment(mut self) -> Self {
        self.mark = Mark::Fragment;
        self
    }

    /// Marks the text as a fragment whose indentation is its own, such as a
    /// block at the top level of a Markdown document: the library reads it
    /// with every line as written, as a whole document of its format without
    /// front matter.
    #[must_use]
    pub fn fragment_as_written(mut self) -> Self {
        self.mark = Mark::AsWritten;
        self
    }

    /// Reads the text as `format`, whatever its name says.
    #[must_use]
    pub fn as_format(mut self, format: Format) -> Self {
        self.format = Some(format);
        self
    }

    /// The input as its whole file and the region of the lines `lines`,
    /// which count from 1 and end before `lines.end`: the library compares
    /// the region by meaning only where both ends of the range fall between
    /// whole things of the file, and otherwise through a normaliser or by
    /// its bytes. The region is read as a fragment, without the indentation
    /// that its lines share, or as written where the caller marks the input
    /// with `fragment_as_written`; a line that the file doesn't hold holds
    /// nothing.
    ///
    /// That indentation can carry meaning in the file: a block of YAML
    /// re-nested under another key by re-indenting it reads the same lines.
    /// So two ranges whose regions differ in it answer `SameApartFrom` with
    /// `Named::RegionIndent`, by meaning in YAML and Markdown, and through a
    /// normaliser or by bytes in any format, and a range's fingerprint
    /// holds it; JSON, TOML and the scripts read a whole range's indentation
    /// as layout. Two ranges as written keep it in their bytes, which then
    /// differ. A range against a fragment or a whole text reads it as
    /// layout, with no named thing.
    #[must_use]
    pub fn lines(mut self, lines: Range<u32>) -> Self {
        // sokf-implements: CMP-1_AC-8
        if self.mark == Mark::Whole {
            self.mark = Mark::Fragment;
        }
        self.region = Some(bytes::region(&self.bytes, &lines));
        self.lines = Some(lines);
        self
    }
}

/// A path that `Input::path` failed to read, with the error of the read.
#[derive(Debug)]
pub struct ReadError {
    path: PathBuf,
    error: io::Error,
}

impl ReadError {
    /// The path that the library failed to read.
    pub fn path(&self) -> &Path {
        &self.path
    }
}
// sokf:end input

impl ReadError {
    fn new(path: PathBuf, error: io::Error) -> ReadError {
        ReadError { path, error }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "failed to read `{}`", self.path.display())
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// How the caller marked an input: a whole text, a fragment without its
/// common indentation, or a fragment as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Whole,
    Fragment,
    AsWritten,
}

impl Mark {
    /// The byte of the mark in a key of the cache: 0 and 1 as the keys of a
    /// whole text and a fragment were before the third mark.
    pub(crate) fn byte(self) -> u8 {
        match self {
            Mark::Whole => 0,
            Mark::Fragment => 1,
            Mark::AsWritten => 2,
        }
    }
}

impl<'a> Input<'a> {
    fn new(bytes: Cow<'a, [u8]>, name: Cow<'a, str>) -> Self {
        Input {
            bytes,
            name,
            mark: Mark::Whole,
            format: None,
            lines: None,
            region: None,
        }
    }

    /// The name that chooses the format.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The last component of the name, which a formatter and the cache read.
    pub(crate) fn file_name(&self) -> &str {
        self.name.rsplit(['/', '\\']).next().unwrap_or_default()
    }

    /// How the caller marked the text.
    pub(crate) fn mark(&self) -> Mark {
        self.mark
    }

    /// Whether the text is a fragment, of either mark.
    pub(crate) fn is_fragment(&self) -> bool {
        self.mark != Mark::Whole
    }

    // sokf-implements: CMP-1_AC-2
    // sokf-implements: CMP-1_AC-3
    // sokf-implements: CMP-1_AC-4
    /// The format that the caller set, or else the format of the name.
    pub(crate) fn format(&self) -> Option<Format> {
        self.format.or_else(|| Format::from_name(&self.name))
    }

    // sokf-implements: CMP-1_AC-1
    /// The bytes of the input, as the caller gave them or as its file held
    /// them when the caller built the input: the whole file of a range.
    pub(crate) fn raw(&self) -> &[u8] {
        &self.bytes
    }

    /// The range of lines that the caller gave, if any.
    pub(crate) fn range(&self) -> Option<&Range<u32>> {
        self.lines.as_ref()
    }

    // sokf-implements: CMP-1_AC-7
    /// Where the region of a range lies in its whole file, or none for an
    /// input without a range.
    pub(crate) fn region(&self) -> Option<&Region> {
        self.region.as_ref()
    }

    /// How the steps after the meaning read the input's bytes, as a byte of
    /// the keys of the cache and of the equal-bytes shortcut: the byte of its
    /// mark, and for a range whose region starts with U+FEFF, which the
    /// region reads as a character and a fragment as a byte order mark, a
    /// byte of its own, 3 more than its mark's.
    pub(crate) fn reading(&self) -> u8 {
        let mark = self.mark.byte();
        if self.region.is_some() && self.text_bytes().starts_with("\u{feff}".as_bytes()) {
            mark + 3
        } else {
            mark
        }
    }

    /// The bytes that the input stands for: the region of a range, or the
    /// whole input.
    pub(crate) fn text_bytes(&self) -> &[u8] {
        match self.region() {
            Some(region) => &self.bytes[region.bytes.clone()],
            None => &self.bytes,
        }
    }
}

/// Shows the name, the number of bytes, the mark and the format of an
/// input, and not its bytes.
impl fmt::Debug for Input<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Input")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .field("mark", &self.mark)
            .field("format", &self.format)
            .field("lines", &self.lines)
            .finish()
    }
}

#[cfg(test)]
mod tests;
