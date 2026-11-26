//! The reader of YAML, which reads a text through the events of saphyr's
//! parser into its representation graph under YAML 1.2, with the order of a
//! mapping's keys, the place of its comments and how a reader of YAML 1.1
//! takes its values as named things.

mod comments;
mod directives;
mod schema;
mod yaml11;

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

use saphyr_parser::{Event, Parser, ScalarStyle, Span, Tag};

use crate::{
    Format, Named, Rules,
    formats::yaml::{
        comments::{Anchors, Offsets},
        directives::Directive,
        schema::{Invalid, Value},
        yaml11::{REFERENCES, Reference},
    },
    reader::{FenceFormats, ParseFailure, Reader},
    stream::{Kind, Stream},
};

/// The version of the rules of YAML, which rises with any change of an
/// answer or a fingerprint of YAML.
const VERSION: u16 = 3;

/// The fewest tokens that the copies of aliases may bring a text to, and
/// the tokens for each byte of the text above it.
const TOKENS: usize = 1_000_000;
const TOKENS_PER_BYTE: usize = 4;

/// The fewest bytes of values that the copies of aliases may write, and the
/// bytes for each byte of the text above it.
const COPIED_BYTES: usize = 64 << 20;
const COPIED_PER_BYTE: usize = 16;

struct Yaml;

static READER: Yaml = Yaml;

/// The reader of the format.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the registry takes the reader of each format's module, or none"
)]
pub(crate) fn reader() -> Option<&'static dyn Reader> {
    Some(&READER)
}

impl Reader for Yaml {
    fn rules(&self, _fences: FenceFormats) -> Rules {
        Rules::new(Format::Yaml, VERSION)
    }

    fn read(
        &self,
        text: &str,
        _fragment: bool,
        _fences: FenceFormats,
    ) -> Result<Stream, ParseFailure> {
        Builder::new(text).run()
    }
}

/// A node that an anchor names: open while its tokens are written, with
/// the numbers of groups and marks before it, then the runs of its tokens,
/// of the groups and of the marks that it holds, which follow each other in
/// the stream because a node's groups and marks are written while it is.
enum Anchored {
    Open { groups: usize, marks: usize },
    Done(Node),
}

#[derive(Clone)]
struct Node {
    tokens: Range<usize>,
    groups: Range<usize>,
    marks: Range<usize>,
}

/// A collection whose tokens are being written.
enum Frame {
    Document {
        open: usize,
    },
    Sequence {
        open: usize,
        anchor: usize,
    },
    Mapping {
        open: usize,
        anchor: usize,
        /// The first token of each pair, and the end of its key.
        pairs: Vec<(usize, usize)>,
        /// Whether the next node is a key.
        key: bool,
    },
}

/// The builder of one text's stream from its events.
struct Builder<'t> {
    text: &'t str,
    offsets: Offsets,
    stream: Stream,
    frames: Vec<Frame>,
    anchors: HashMap<usize, Anchored>,
    /// The key that each reference of YAML 1.1 reads for each leaf, by the
    /// leaf's index, none where no key equals it.
    keys: BTreeMap<usize, [Option<Vec<u8>>; 3]>,
    /// The lines of the text that start with `%`: each is a directive of
    /// the next document after it where no scalar holds it.
    directives: Vec<Directive>,
    /// The first of `directives` that no document read so far took.
    directive: usize,
    /// The span of the first `%TAG` directive of the document being read
    /// that writes each prefix.
    tags: HashMap<String, Range<usize>>,
    /// The offset of the `---` of each document with directives, and the
    /// index of the document's `Open`.
    markers: Vec<(usize, usize)>,
    /// The bytes of the tokens and marks that aliases have written.
    copied: usize,
    /// The content of each scalar, in bytes.
    masks: Vec<Range<usize>>,
    /// The content of each quoted scalar, in bytes, between its quotes.
    quoted: Vec<Range<usize>>,
    limit: usize,
    byte_limit: usize,
}

impl<'t> Builder<'t> {
    fn new(text: &'t str) -> Builder<'t> {
        Builder {
            text,
            offsets: Offsets::new(text),
            stream: Stream::new(),
            frames: Vec::new(),
            anchors: HashMap::new(),
            keys: BTreeMap::new(),
            directives: Vec::new(),
            directive: 0,
            tags: HashMap::new(),
            markers: Vec::new(),
            copied: 0,
            masks: Vec::new(),
            quoted: Vec::new(),
            limit: TOKENS.max(text.len().saturating_mul(TOKENS_PER_BYTE)),
            byte_limit: COPIED_BYTES.max(text.len().saturating_mul(COPIED_PER_BYTE)),
        }
    }

    // sokf-implements: FMT-8_AC-4
    fn run(mut self) -> Result<Stream, ParseFailure> {
        self.directives = directives::directives(self.text);
        let mut parser = Parser::new_from_str(self.text);
        while let Some(event) = parser.next_event() {
            let (event, span) = event.map_err(|error| ParseFailure {
                line: u32::try_from(error.marker().line()).unwrap_or(u32::MAX),
                message: error.info().to_owned(),
            })?;
            self.event(event, span)?;
        }
        self.byte_order_marks()?;
        self.comments();
        self.line_breaks_of_yaml11()?;
        Ok(self.stream)
    }

    fn span(&self, span: Span) -> Range<usize> {
        let start = self.offsets.byte(span.start.index());
        let end = self.offsets.byte(span.end.index());
        start..end.max(start)
    }

    fn event(&mut self, event: Event<'_>, span: Span) -> Result<(), ParseFailure> {
        let span = self.span(span);
        match event {
            // sokf-implements: FMT-5_AC-10
            Event::DocumentStart(_) => {
                // sokf-implements: FMT-5_AC-22
                // An anchor names a node of its own document alone.
                self.anchors.clear();
                let (value, directives) = self.document(span.start)?;
                // sokf-implements: FMT-5_AC-25
                // sokf-implements: FMT-5_AC-26
                // The document spans from its first directive, and each
                // directive is a leaf of it before its content.
                let start = directives
                    .first()
                    .map_or(span.start, |first| first.span.start);
                let open = self.stream.open(&value, start..span.end);
                self.tags.clear();
                for directive in &directives {
                    if let Some(prefix) = directive.tag_prefix() {
                        self.tags
                            .entry(prefix.to_owned())
                            .or_insert_with(|| directive.span.clone());
                    }
                }
                if !directives.is_empty() {
                    self.markers.push((span.start, open));
                }
                for directive in &directives {
                    self.stream.leaf(&directive.value(), directive.span.clone());
                }
                self.frames.push(Frame::Document { open });
            }
            Event::DocumentEnd => {
                if let Some(Frame::Document { open }) = self.frames.pop() {
                    self.close(open, span);
                }
            }
            Event::Scalar(value, style, anchor, tag) => {
                self.refer(tag.as_deref(), &span);
                self.starting();
                let start = self.opened();
                let index = self.scalar(&value, style, tag.as_deref(), span)?;
                self.name(anchor, start, index);
                self.done();
            }
            // sokf-implements: FMT-5_AC-5
            Event::SequenceStart(anchor, tag) => {
                self.refer(tag.as_deref(), &span);
                self.starting();
                self.open_name(anchor);
                let open = self.stream.open(&collection(b'q', tag.as_deref()), span);
                self.frames.push(Frame::Sequence { open, anchor });
            }
            Event::MappingStart(anchor, tag) => {
                self.refer(tag.as_deref(), &span);
                self.starting();
                self.open_name(anchor);
                let open = self.stream.open(&collection(b'm', tag.as_deref()), span);
                self.frames.push(Frame::Mapping {
                    open,
                    anchor,
                    pairs: Vec::new(),
                    key: true,
                });
            }
            Event::SequenceEnd => {
                if let Some(Frame::Sequence { open, anchor }) = self.frames.pop() {
                    let close = self.close(open, span);
                    self.close_name(anchor, open, close);
                    self.done();
                }
            }
            Event::MappingEnd => {
                if let Some(Frame::Mapping {
                    open,
                    anchor,
                    pairs,
                    ..
                }) = self.frames.pop()
                {
                    self.mapping(open, &pairs)?;
                    let close = self.close(open, span);
                    self.close_name(anchor, open, close);
                    self.done();
                }
            }
            Event::Alias(anchor) => {
                self.starting();
                self.alias(anchor, span)?;
                self.done();
            }
            Event::StreamStart | Event::StreamEnd | Event::Nothing => {}
        }
        Ok(())
    }

    // sokf-implements: FMT-5_AC-20
    // sokf-implements: FMT-5_AC-21
    /// The value of a document's `Open` and its directives, those before it
    /// that no scalar holds: `d`, and the version of its `%YAML` directive
    /// where that isn't 1.2, which YAML 1.2 assumes without one, so that a
    /// range of the document never reads alone as the document reads it. A
    /// version of another major version doesn't parse.
    fn document(&mut self, start: usize) -> Result<(Vec<u8>, Vec<Directive>), ParseFailure> {
        let mut value = b"d".to_vec();
        let first = self.directive;
        self.directive +=
            self.directives[first..].partition_point(|directive| directive.span.start < start);
        // sokf-implements: FMT-5_AC-28
        // A line of a scalar's content that starts as a directive is none.
        let directives: Vec<Directive> = self.directives[first..self.directive]
            .iter()
            .filter(|directive| !comments::masked(&self.masks, directive.span.start))
            .cloned()
            .collect();
        let version = directives.iter().rev().find_map(|directive| {
            directive
                .version()
                .map(|version| (directive.span.start, version))
        });
        if let Some((at, version)) = version {
            if version.split('.').next() != Some("1") {
                return Err(ParseFailure {
                    line: self.line(at),
                    message: format!("YAML {version} is no version 1 of YAML"),
                });
            }
            if version != "1.2" {
                value.push(b' ');
                value.extend_from_slice(version.as_bytes());
            }
        }
        Ok((value, directives))
    }

    // sokf-implements: FMT-5_AC-29
    /// Records that a node whose tag a `%TAG` directive of its document
    /// resolves refers to the directive: the first directive whose prefix as
    /// written is the prefix that saphyr resolved the tag to, so that each
    /// node makes one reference at most.
    fn refer(&mut self, tag: Option<&Tag>, span: &Range<usize>) {
        if let Some(directive) = tag.and_then(|tag| self.tags.get(&tag.handle)) {
            self.stream.reference(span.clone(), directive.clone());
        }
    }

    /// Notes the first token of a node that starts, where it starts a pair.
    fn starting(&mut self) {
        let next = self.stream.len();
        if let Some(Frame::Mapping {
            pairs, key: true, ..
        }) = self.frames.last_mut()
        {
            pairs.push((next, next));
        }
    }

    /// Notes the end of a node, which ends a key or a pair.
    fn done(&mut self) {
        let next = self.stream.len();
        if let Some(Frame::Mapping { pairs, key, .. }) = self.frames.last_mut() {
            if *key && let Some(pair) = pairs.last_mut() {
                pair.1 = next;
            }
            *key = !*key;
        }
    }

    /// The numbers of groups and marks before a node.
    fn opened(&self) -> (usize, usize) {
        (self.stream.groups.len(), self.stream.marks.len())
    }

    /// Names a scalar that has been written.
    fn name(&mut self, anchor: usize, (groups, marks): (usize, usize), index: usize) {
        if anchor != 0 {
            let node = Node {
                tokens: index..index + 1,
                groups: groups..self.stream.groups.len(),
                marks: marks..self.stream.marks.len(),
            };
            self.anchors.insert(anchor, Anchored::Done(node));
        }
    }

    /// Notes a collection that an anchor names and that starts.
    fn open_name(&mut self, anchor: usize) {
        if anchor != 0 {
            let (groups, marks) = self.opened();
            self.anchors
                .insert(anchor, Anchored::Open { groups, marks });
        }
    }

    /// Names a collection whose `Close` has been written.
    fn close_name(&mut self, anchor: usize, open: usize, close: usize) {
        if let Some(Anchored::Open { groups, marks }) = self.anchors.get(&anchor) {
            let node = Node {
                tokens: open..close + 1,
                groups: *groups..self.stream.groups.len(),
                marks: *marks..self.stream.marks.len(),
            };
            self.anchors.insert(anchor, Anchored::Done(node));
        }
    }

    /// Writes the `Close` of a collection, and spans its `Open` to it.
    fn close(&mut self, open: usize, span: Range<usize>) -> usize {
        // saphyr's span of a flow collection's end runs on over the comment
        // after its bracket.
        let span = match self.text.as_bytes().get(span.start) {
            Some(b']' | b'}') => span.start..span.start + 1,
            _ => span,
        };
        let end = span.end;
        let close = self.stream.close(span);
        let open_span = &mut self.stream.tokens[open].span;
        open_span.end = end.max(open_span.start);
        close
    }

    // sokf-implements: FMT-5_AC-3
    // sokf-implements: FMT-5_AC-12
    // sokf-implements: FMT-5_AC-16
    // sokf-implements: FMT-5_AC-19
    /// Writes a scalar's leaf, its value under YAML 1.2, and a mark of
    /// `yaml11-value` where a reference reads it otherwise.
    fn scalar(
        &mut self,
        value: &str,
        style: ScalarStyle,
        tag: Option<&Tag>,
        span: Range<usize>,
    ) -> Result<usize, ParseFailure> {
        let tag = tag.map(|tag| format!("{}{}", tag.handle, tag.suffix));
        let plain = style == ScalarStyle::Plain;
        let resolved = match &tag {
            Some(tag) => schema::tagged(value, tag),
            None if plain => schema::plain(value),
            None => Ok(Value::Str(value.to_owned())),
        };
        let resolved = resolved.map_err(|Invalid(message)| ParseFailure {
            line: self.line(span.start),
            message,
        })?;
        let content = comments::content_start(self.text, span.clone());
        let end = match style {
            ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => {
                comments::quoted_end(self.text, content, span.end)
            }
            _ => span.end,
        };
        if matches!(style, ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted) {
            self.quoted.push(content..end);
        }
        let block = matches!(style, ScalarStyle::Literal | ScalarStyle::Folded);
        self.masks
            .push(comments::mask(self.text, content, end, block));
        let encoding = resolved.encode();
        let index = self.stream.leaf(&encoding, content..end);
        // A scalar of another style, of another tag than a core one, or
        // whose text no type of YAML 1.1 matches, reads as YAML 1.2 reads
        // it under every reference.
        let readings = match &tag {
            // PyYAML and ruamel.yaml resolve a scalar of the non-specific tag
            // as a plain one, whatever its style.
            Some(tag) if tag == "!" => Some(REFERENCES.map(|reference| match reference {
                Reference::Repository => resolved.clone(),
                _ => yaml11::plain(reference, value),
            })),
            Some(tag) => schema::core_tag(tag)
                .map(|core| REFERENCES.map(|reference| yaml11::tagged(reference, value, core))),
            None if plain && yaml11::can_match(value) => {
                Some(REFERENCES.map(|reference| yaml11::plain(reference, value)))
            }
            None => None,
        };
        if let Some(readings) = &readings
            && readings.iter().any(|reading| *reading != resolved)
        {
            let mut mark = Vec::new();
            for reading in readings {
                push_bytes(&mut mark, &reading.encode());
            }
            self.stream.mark(Named::Yaml11Value, index, &mark);
        }
        // A key whose reading keys as its leaf's value needs no entry.
        let keys = match readings {
            Some(readings) => Some(readings.map(|reading| reading.key())),
            None if resolved.keys_as_its_encoding() => None,
            None => Some(std::array::from_fn(|_| resolved.key())),
        };
        if let Some(keys) = keys
            && keys.iter().any(|key| key.as_deref() != Some(&encoding[..]))
        {
            self.keys.insert(index, keys);
        }
        Ok(index)
    }

    // sokf-implements: FMT-5_AC-1
    /// Writes a copy of the node that an alias names, with its groups and
    /// marks, at the alias's span.
    fn alias(&mut self, anchor: usize, span: Range<usize>) -> Result<(), ParseFailure> {
        let Some(Anchored::Done(node)) = self.anchors.get(&anchor) else {
            return Err(ParseFailure {
                line: self.line(span.start),
                message: "an alias names a node that isn't complete".to_owned(),
            });
        };
        let node = node.clone();
        let range = node.tokens;
        let bytes: usize = self.stream.tokens[range.clone()]
            .iter()
            .map(|token| token.value.len())
            .chain(
                self.stream.marks[node.marks.clone()]
                    .iter()
                    .map(|mark| mark.value.len()),
            )
            .sum();
        let key_bytes: usize = self
            .keys
            .range(range.clone())
            .flat_map(|(_, keys)| keys.iter().flatten().map(Vec::len))
            .sum();
        self.copied = self.copied.saturating_add(bytes).saturating_add(key_bytes);
        if self.stream.len().saturating_add(range.len()) > self.limit
            || self.copied > self.byte_limit
        {
            return Err(ParseFailure {
                line: self.line(span.start),
                message: format!(
                    "the aliases write more than {} tokens or {} bytes",
                    self.limit, self.byte_limit
                ),
            });
        }
        // sokf-implements: FMT-5_AC-23
        let named = self.stream.tokens[range.start].span.clone();
        self.stream.reference(span.clone(), named);
        let start = self.stream.len();
        let shift = |index: usize| index - range.start + start;
        for index in range.clone() {
            let token = &self.stream.tokens[index];
            let (kind, value) = (token.kind, token.value.clone());
            // The first token spans the alias, and the others stand empty
            // at its end, so that a comment before the alias leads the
            // copy's first token, as one before the node itself would.
            let at = if index == range.start {
                span.clone()
            } else {
                span.end..span.end
            };
            match kind {
                Kind::Open => self.stream.open(&value, at),
                Kind::Close => self.stream.close(at),
                Kind::Leaf => self.stream.leaf(&value, at),
            };
        }
        for index in node.groups {
            let group = &self.stream.groups[index];
            let named = group.named;
            let children = group
                .children
                .iter()
                .map(|child| shift(child.start)..shift(child.end))
                .collect();
            self.stream.group(named, children, span.clone());
        }
        for index in node.marks {
            let mark = &self.stream.marks[index];
            let (named, token, value) = (mark.named, shift(mark.token), mark.value.clone());
            self.stream.mark(named, token, &value);
        }
        let keys: Vec<_> = self
            .keys
            .range(range.clone())
            .map(|(token, keys)| (shift(*token), keys.clone()))
            .collect();
        self.keys.extend(keys);
        Ok(())
    }

    // sokf-implements: FMT-5_AC-4
    // sokf-implements: FMT-5_AC-6
    /// Checks a mapping's keys, marks its pairs as a group of `key-order`,
    /// and marks the order of the keys that a reader of YAML 1.1 reads as
    /// one key.
    fn mapping(&mut self, open: usize, pairs: &[(usize, usize)]) -> Result<(), ParseFailure> {
        let end = self.stream.len();
        let keys: Vec<Range<usize>> = pairs.iter().map(|(start, key)| *start..*key).collect();
        let mut seen = HashSet::new();
        for key in &keys {
            let identity = if self.is_leaf(key) {
                Cow::Borrowed(&*self.stream.tokens[key.start].value)
            } else {
                Cow::Owned(self.encoding(key.clone()))
            };
            if !seen.insert((self.is_leaf(key), identity)) {
                let at = self
                    .stream
                    .tokens
                    .get(key.start)
                    .map_or(0, |token| token.span.start);
                return Err(ParseFailure {
                    line: self.line(at),
                    message: "a mapping holds a key twice".to_owned(),
                });
            }
        }
        let collections = keys.iter().filter(|key| !self.is_leaf(key)).count();
        if !pairs.is_empty() && collections < 2 {
            let children = pairs
                .iter()
                .enumerate()
                .map(|(at, (start, _))| *start..pairs.get(at + 1).map_or(end, |next| next.0))
                .collect();
            let span = self.stream.tokens[open].span.clone();
            self.stream.group(Named::KeyOrder, children, span);
        }
        self.collisions(open, &keys);
        Ok(())
    }

    fn is_leaf(&self, key: &Range<usize>) -> bool {
        key.len() == 1 && self.stream.tokens[key.start].kind == Kind::Leaf
    }

    // sokf-implements: FMT-5_AC-17
    /// Marks the mapping's `Open` with its keys in the order of the text,
    /// where a reference reads two of its keys as one.
    fn collisions(&mut self, open: usize, keys: &[Range<usize>]) {
        let scalars: Vec<usize> = keys
            .iter()
            .filter(|key| self.is_leaf(key))
            .map(|key| key.start)
            .collect();
        let mut colliding = false;
        for reference in 0..REFERENCES.len() {
            let mut seen = HashSet::new();
            let mut wild = 0;
            let mut others = 0;
            for leaf in &scalars {
                let key = self.keys.get(leaf).map_or_else(
                    || Some(&*self.stream.tokens[*leaf].value),
                    |keys| keys[reference].as_deref(),
                );
                match key {
                    Some(schema::WILD) => wild += 1,
                    Some(key) => {
                        colliding |= !seen.insert(key);
                        others += 1;
                    }
                    None => {}
                }
            }
            colliding |= wild > 1 || (wild == 1 && others > 0);
        }
        if colliding {
            let mut mark = Vec::new();
            for leaf in &scalars {
                push_bytes(&mut mark, &self.stream.tokens[*leaf].value);
            }
            self.stream.mark(Named::Yaml11Value, open, &mark);
        }
    }

    /// The encoding of a run of tokens, by their kinds and values.
    fn encoding(&self, range: Range<usize>) -> Vec<u8> {
        let mut out = Vec::new();
        for token in &self.stream.tokens[range] {
            out.push(token.kind as u8);
            push_bytes(&mut out, &token.value);
        }
        out
    }

    // sokf-implements: FMT-1_AC-6
    // sokf-implements: FMT-1_AC-7
    // sokf-implements: FMT-5_AC-9
    /// Adds the comments of the text, outside the content of its scalars,
    /// each with its anchor.
    fn comments(&mut self) {
        self.masks.sort_by_key(|mask| (mask.start, mask.end));
        let found = comments::find(self.text, &self.masks);
        let anchors = Anchors::new(&self.stream.tokens);
        for comment in found {
            let mut anchor = anchors.of(self.text, &comment.span);
            if !anchor.trails {
                anchor.token = self.before_marker(comment.span.start, anchor.token);
            }
            if anchor.trails {
                self.stream
                    .trailing_comment(comment.text, anchor.token, comment.span);
            } else {
                self.stream
                    .comment(comment.text, anchor.token, comment.span);
            }
        }
    }

    /// The anchor of a comment that leads `token`: the `Open` of a document
    /// with directives where the comment stands after the document's first
    /// directive and before its `---`, and `token` lies past the `---`, as
    /// such a comment leads the `Open` of a document without directives,
    /// which starts at its `---`; else `token`. A comment that moves across
    /// the `---` then gives `comment-place` with directives too.
    fn before_marker(&self, at: usize, token: usize) -> usize {
        let next = self.markers.partition_point(|(marker, _)| *marker <= at);
        match self.markers.get(next) {
            Some(&(marker, open))
                if self.stream.tokens[open].span.start <= at
                    && self
                        .stream
                        .tokens
                        .get(token)
                        .is_none_or(|anchor| anchor.span.start >= marker) =>
            {
                open
            }
            _ => token,
        }
    }

    // sokf-implements: FMT-5_AC-24
    /// Fails where a U+FEFF stands outside a quoted scalar. YAML 1.2 allows
    /// the character as a byte order mark at the start of a document, which
    /// saphyr skips, and as content in a quoted scalar alone, and the rules
    /// for bytes already dropped the mark of the text, so a U+FEFF that is
    /// left is a character, not a mark.
    fn byte_order_marks(&self) -> Result<(), ParseFailure> {
        // The events give the scalars in the order of the text.
        for (at, _) in self.text.match_indices('\u{feff}') {
            let after = self.quoted.partition_point(|range| range.end <= at);
            if !self
                .quoted
                .get(after)
                .is_some_and(|range| range.contains(&at))
            {
                return Err(ParseFailure {
                    line: self.line(at),
                    message: "a U+FEFF stands outside a quoted scalar".to_owned(),
                });
            }
        }
        Ok(())
    }

    // sokf-implements: FMT-5_AC-18
    /// Marks a text that holds a line break of YAML 1.1 that YAML 1.2
    /// doesn't read as one with its whole text, so that any other text
    /// differs from it in `yaml11-value`.
    fn line_breaks_of_yaml11(&mut self) -> Result<(), ParseFailure> {
        let Some(at) = self.text.find(['\u{85}', '\u{2028}', '\u{2029}']) else {
            return Ok(());
        };
        if self.stream.tokens.is_empty() {
            return Err(ParseFailure {
                line: self.line(at),
                message: "a line break of YAML 1.1 stands in a text without a node".to_owned(),
            });
        }
        self.stream
            .mark(Named::Yaml11Value, 0, self.text.as_bytes());
        Ok(())
    }

    /// The line, from 1, of a byte offset.
    fn line(&self, at: usize) -> u32 {
        let before = self.text.get(..at).unwrap_or(self.text);
        let lines = before.matches(['\n', '\r']).count() + 1;
        u32::try_from(lines).unwrap_or(u32::MAX)
    }
}

/// The value of a collection's `Open`: its kind, and a tag other than its
/// kind's own and the non-specific `!`.
fn collection(kind: u8, tag: Option<&Tag>) -> Vec<u8> {
    let mut value = vec![kind];
    if let Some(tag) = tag {
        let tag = format!("{}{}", tag.handle, tag.suffix);
        let own = if kind == b'm' {
            "tag:yaml.org,2002:map"
        } else {
            "tag:yaml.org,2002:seq"
        };
        if tag != "!" && tag != own {
            value.extend_from_slice(tag.as_bytes());
        }
    }
    value
}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests;
