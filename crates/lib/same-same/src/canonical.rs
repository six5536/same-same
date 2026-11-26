//! The stream comparer: the canonical form of a stream of meaning, with the
//! arrangement of each named thing kept apart.
//!
//! The canonical form sorts the children of each group by their encoding,
//! the innermost groups first, and lists the comments' texts in the order of
//! their anchors in the sorted tokens. Two streams have equal canonical
//! forms exactly where they differ in named things alone, and the
//! arrangements then say in which.

use std::ops::Range;

use crate::{
    Named, NamedSet,
    bytes::Prepared,
    stream::{Group, Kind, Stream},
};

/// The markers of the canonical encoding, which make it free of prefixes:
/// every element starts with a marker and gives its length or its count.
const TOKEN: u8 = 1;
const GROUP: u8 = 2;
const CHILD: u8 = 3;
const COMMENTS: u8 = 4;
const ANCHORS: u8 = 5;
const MARKS: u8 = 6;

/// The named things whose arrangement is the order of a group's children.
const ORDERS: [Named; 3] = [Named::KeyOrder, Named::ImportOrder, Named::ClassOrder];

// sokf:begin canonical
/// The canonical form of one text: its encoding with every named thing set
/// aside, and the arrangement of each named thing that the text holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Canonical {
    /// The encoding of the sorted tokens and of the comments' texts.
    pub core: Vec<u8>,
    /// The arrangement of each named thing, by its index in `Named`, none
    /// where the text holds none of it.
    pub arrangements: [Option<Vec<u8>>; Named::COUNT],
    /// The index of each token of the stream, in the canonical order.
    pub order: Vec<usize>,
}
// sokf:end canonical

impl Canonical {
    // sokf-implements: CMP-6_AC-3
    // sokf-implements: FMT-1_AC-3
    // sokf-implements: FMT-1_AC-4
    /// The named things in which two canonical forms differ, or none where
    /// their encodings differ.
    pub(crate) fn differences(&self, other: &Canonical) -> Option<NamedSet> {
        if self.core != other.core {
            return None;
        }
        Some(self.arrangements_differ(other))
    }

    /// The named things whose arrangements differ, whatever the encodings,
    /// `region-indent` only where both hold one.
    pub(crate) fn arrangements_differ(&self, other: &Canonical) -> NamedSet {
        Named::ALL
            .iter()
            .copied()
            .filter(|named| {
                named.differ(
                    self.arrangements[named.index()].as_ref(),
                    other.arrangements[named.index()].as_ref(),
                )
            })
            .collect()
    }

    // sokf-implements: CMP-11_AC-14
    /// The canonical form of the bytes alone: the prepared bytes, and the
    /// arrangements of `line-endings`, `byte-order-mark` and, for the region
    /// of a range, `region-indent`, which a normaliser and the bytes can't
    /// tell to be layout.
    pub(crate) fn of_bytes(prepared: &Prepared<'_>) -> Canonical {
        let mut arrangements: [Option<Vec<u8>>; Named::COUNT] = std::array::from_fn(|_| None);
        arrangements[Named::LineEndings.index()] = prepared.line_endings();
        arrangements[Named::ByteOrderMark.index()] = prepared.byte_order_mark();
        arrangements[Named::RegionIndent.index()] = prepared.region_indent().map(<[u8]>::to_vec);
        Canonical {
            core: prepared.bytes().to_vec(),
            arrangements,
            order: Vec::new(),
        }
    }
}

// sokf-implements: FMT-1_AC-1
// sokf-implements: FMT-1_AC-2
/// The canonical form of a stream, whose format reports the named things of
/// `named`, beside `line-endings` and `byte-order-mark`, which the bytes
/// reader gives, and `region-indent` of a range, where `named` holds it. A
/// group of another named thing, or one that breaks the shape of a group,
/// is left out, so its children's order counts; where `named` holds no
/// `comment-place`, the comments' anchors count.
pub(crate) fn canonical(stream: &Stream, named: NamedSet, prepared: &Prepared<'_>) -> Canonical {
    let tree = Tree::new(stream, named);
    let piece = tree.run(0..stream.tokens.len(), &tree.top);
    let mut arrangements: [Option<Vec<u8>>; Named::COUNT] = std::array::from_fn(|_| None);
    for (slot, order) in ORDERS.iter().enumerate() {
        if !piece.orders[slot].is_empty() {
            arrangements[order.index()] = Some(piece.orders[slot].clone());
        }
    }
    let mut core = piece.bytes;
    let place = places(stream, &piece.order);
    let comments = comments(stream, &place);
    push_count(&mut core, COMMENTS, comments.len());
    for (index, _) in &comments {
        push_bytes(&mut core, stream.comments[*index].text.as_bytes());
    }
    let mut anchors = Vec::new();
    for (_, anchor) in &comments {
        anchors.extend_from_slice(&(*anchor as u64).to_le_bytes());
    }
    if named.contains(Named::CommentPlace) {
        if !comments.is_empty() {
            arrangements[Named::CommentPlace.index()] = Some(anchors);
        }
    } else {
        push_count(&mut core, ANCHORS, comments.len());
        core.extend_from_slice(&anchors);
    }
    marks(stream, named, &place, &mut core, &mut arrangements);
    arrangements[Named::LineEndings.index()] = prepared.line_endings();
    arrangements[Named::ByteOrderMark.index()] = prepared.byte_order_mark();
    arrangements[Named::RegionIndent.index()] = region_indent(named, prepared);
    Canonical {
        core,
        arrangements,
        order: piece.order,
    }
}

// sokf-implements: FMT-1_AC-8
// sokf-implements: CMP-12_AC-26
/// The arrangement of `region-indent` of a range read by meaning: the
/// indentation that all its region's lines share, where the format reads
/// indentation as structure, and none elsewhere. Where a format reads it
/// only inside a leaf, such as a string of several lines of TOML, a range
/// whose indentation lies in a leaf isn't whole, because its lines read
/// alone give the leaf another value, so it compares by its bytes.
pub(crate) fn region_indent(named: NamedSet, prepared: &Prepared<'_>) -> Option<Vec<u8>> {
    named
        .contains(Named::RegionIndent)
        .then(|| prepared.region_indent().map(<[u8]>::to_vec))
        .flatten()
}

/// The canonical place of each token of a stream.
fn places(stream: &Stream, order: &[usize]) -> Vec<usize> {
    let mut place = vec![0; stream.tokens.len()];
    for (canonical, token) in order.iter().enumerate() {
        place[*token] = canonical;
    }
    place
}

/// Adds the marks of each named thing, in the canonical order of their
/// tokens, to its arrangement where the format reports it, and to the core
/// otherwise, so that what a mark sets aside counts where nothing reports
/// it. The bytes reader alone gives `line-endings` and `byte-order-mark`.
fn marks(
    stream: &Stream,
    named: NamedSet,
    place: &[usize],
    core: &mut Vec<u8>,
    arrangements: &mut [Option<Vec<u8>>; Named::COUNT],
) {
    for of in Named::ALL.iter().copied() {
        let marks = marks_of(stream, of, place);
        if marks.is_empty() {
            continue;
        }
        let mut encoding = Vec::new();
        push_count(&mut encoding, MARKS, marks.len());
        for (token, index) in marks {
            encoding.extend_from_slice(&(token as u64).to_le_bytes());
            push_bytes(&mut encoding, &stream.marks[index].value);
        }
        if marks_count(of, named) {
            core.push(MARKS);
            push_bytes(core, of.name().as_bytes());
            core.extend_from_slice(&encoding);
        } else {
            arrangements[of.index()]
                .get_or_insert_with(Vec::new)
                .extend_from_slice(&encoding);
        }
    }
}

/// Whether the marks of a named thing join the core: where the format
/// doesn't report the named thing, and always for those of the bytes, which
/// the bytes reader alone gives.
fn marks_count(of: Named, named: NamedSet) -> bool {
    let bytes = matches!(of, Named::LineEndings | Named::ByteOrderMark);
    !named.contains(of) || bytes
}

/// The marks of one named thing in the canonical order of their tokens, each
/// as the canonical place of its token and its index; a token out of range is
/// the end.
fn marks_of(stream: &Stream, of: Named, place: &[usize]) -> Vec<(usize, usize)> {
    let mut marks: Vec<(usize, usize)> = stream
        .marks
        .iter()
        .enumerate()
        .filter(|(_, mark)| mark.named == of)
        .map(|(index, mark)| {
            let token = place
                .get(mark.token)
                .copied()
                .unwrap_or(stream.tokens.len());
            (token, index)
        })
        .collect();
    marks.sort_by_key(|(token, _)| *token);
    marks
}

/// The comments in canonical order, each as its index and its canonical
/// place: twice the canonical place of its anchor, and one more where it
/// trails the anchor. A comment is ordered by its place, and comments of one
/// place keep the order of the text.
fn comments(stream: &Stream, place: &[usize]) -> Vec<(usize, usize)> {
    let mut comments: Vec<(usize, usize)> = stream
        .comments
        .iter()
        .enumerate()
        .map(|(index, comment)| {
            // An anchor out of range is the end, so the comment's text still
            // counts.
            let anchor = match place.get(comment.anchor) {
                Some(place) => 2 * place + usize::from(comment.trails),
                None => 2 * stream.tokens.len(),
            };
            (index, anchor)
        })
        .collect();
    comments.sort_by_key(|(_, anchor)| *anchor);
    comments
}

/// One encoded run of tokens: its encoding, its tokens in canonical order,
/// and the arrangements of the groups that it holds, for each of `ORDERS`.
#[derive(Default)]
struct Piece {
    bytes: Vec<u8>,
    order: Vec<usize>,
    orders: [Vec<u8>; 3],
}

impl Piece {
    fn append(&mut self, other: Piece) {
        self.bytes.extend_from_slice(&other.bytes);
        self.order.extend(other.order);
        for (mine, theirs) in self.orders.iter_mut().zip(other.orders) {
            mine.extend_from_slice(&theirs);
        }
    }
}

/// The groups that keep their shape, nested as their spans nest.
struct Tree<'s> {
    stream: &'s Stream,
    /// The groups, each with the groups directly inside each of its
    /// children.
    nodes: Vec<Node<'s>>,
    /// The groups that lie in no other.
    top: Vec<usize>,
}

struct Node<'s> {
    group: &'s Group,
    /// For each child, the indexes in `nodes` of the groups directly in it.
    nested: Vec<Vec<usize>>,
}

impl<'s> Tree<'s> {
    fn new(stream: &'s Stream, named: NamedSet) -> Tree<'s> {
        let mut groups: Vec<&Group> = stream
            .groups
            .iter()
            .filter(|group| {
                ORDERS.contains(&group.named)
                    && named.contains(group.named)
                    && has_shape(stream, group)
            })
            .collect();
        groups.sort_by_key(|group| (extent(group).start, std::cmp::Reverse(extent(group).end)));
        let mut tree = Tree {
            stream,
            nodes: Vec::new(),
            top: Vec::new(),
        };
        // The groups that hold the current one, outermost first.
        let mut open: Vec<usize> = Vec::new();
        for group in groups {
            let span = extent(group);
            while open
                .last()
                .is_some_and(|node| extent(tree.nodes[*node].group).end <= span.start)
            {
                open.pop();
            }
            let parent = match open.last() {
                None => None,
                Some(node) => {
                    let child = tree.nodes[*node]
                        .group
                        .children
                        .iter()
                        .position(|child| child.start <= span.start && span.end <= child.end);
                    match child {
                        Some(child) => Some((*node, child)),
                        // The group crosses the edge of a child of another.
                        None => continue,
                    }
                }
            };
            let index = tree.nodes.len();
            tree.nodes.push(Node {
                group,
                nested: vec![Vec::new(); group.children.len()],
            });
            match parent {
                None => tree.top.push(index),
                Some((node, child)) => tree.nodes[node].nested[child].push(index),
            }
            open.push(index);
        }
        tree
    }

    /// The encoding of a run of tokens that holds the groups `nested`, in
    /// the order of their spans.
    fn run(&self, range: Range<usize>, nested: &[usize]) -> Piece {
        let mut piece = Piece::default();
        let mut next = range.start;
        for node in nested {
            let span = extent(self.nodes[*node].group);
            self.tokens(&mut piece, next..span.start);
            piece.append(self.group(*node));
            next = span.end;
        }
        self.tokens(&mut piece, next..range.end);
        piece
    }

    fn tokens(&self, piece: &mut Piece, range: Range<usize>) {
        for index in range {
            let token = &self.stream.tokens[index];
            piece.bytes.push(TOKEN);
            piece.bytes.push(match token.kind {
                Kind::Open => 0,
                Kind::Close => 1,
                Kind::Leaf => 2,
            });
            push_bytes(&mut piece.bytes, &token.value);
            piece.order.push(index);
        }
    }

    /// The encoding of a group: its children sorted by their encodings, and
    /// the rank of each child, in the order of the text, as its arrangement.
    fn group(&self, node: usize) -> Piece {
        let Node { group, nested } = &self.nodes[node];
        let children: Vec<Piece> = group
            .children
            .iter()
            .zip(nested)
            .map(|(child, nested)| self.run(child.clone(), nested))
            .collect();
        let mut sorted: Vec<usize> = (0..children.len()).collect();
        sorted.sort_by(|x, y| children[*x].bytes.cmp(&children[*y].bytes));
        let mut ranks = vec![0_u64; children.len()];
        for pair in 1..sorted.len() {
            let (before, child) = (sorted[pair - 1], sorted[pair]);
            let step = u64::from(children[before].bytes != children[child].bytes);
            ranks[child] = ranks[before] + step;
        }
        let slot = ORDERS
            .iter()
            .position(|order| *order == group.named)
            .unwrap_or_default();
        let mut piece = Piece::default();
        push_count(&mut piece.bytes, GROUP, children.len());
        piece
            .bytes
            .push(u8::try_from(group.named.index()).unwrap_or(u8::MAX));
        push_count(&mut piece.orders[slot], 0, children.len());
        for rank in ranks {
            piece.orders[slot].extend_from_slice(&rank.to_le_bytes());
        }
        let mut children: Vec<Option<Piece>> = children.into_iter().map(Some).collect();
        for index in sorted {
            if let Some(child) = children[index].take() {
                piece.bytes.push(CHILD);
                push_bytes(&mut piece.bytes, &child.bytes);
                piece.order.extend(child.order);
                for (mine, theirs) in piece.orders.iter_mut().zip(child.orders) {
                    mine.extend_from_slice(&theirs);
                }
            }
        }
        piece
    }
}

/// Whether the canonical form keeps every group of a stream whose format
/// reports `named`, and anchors every comment in range, which a reader's
/// tests check of each stream that it builds.
#[cfg(test)]
pub(crate) fn keeps_shape(stream: &Stream, named: NamedSet) -> bool {
    let tree = Tree::new(stream, named);
    tree.nodes.len() == stream.groups.len()
        && stream
            .comments
            .iter()
            .all(|comment| comment.anchor <= stream.tokens.len())
        && stream
            .marks
            .iter()
            .all(|mark| mark.token < stream.tokens.len())
}

/// The run of tokens that a group's children cover.
fn extent(group: &Group) -> Range<usize> {
    let start = group.children.first().map_or(0, |child| child.start);
    let end = group.children.last().map_or(0, |child| child.end);
    start..end
}

/// Whether a group's children are runs of tokens that follow each other
/// with nothing between them, each opening as many nodes as it closes.
fn has_shape(stream: &Stream, group: &Group) -> bool {
    !group.children.is_empty()
        && group
            .children
            .windows(2)
            .all(|pair| pair[0].end == pair[1].start)
        && group.children.iter().all(|child| {
            child.start < child.end && child.end <= stream.tokens.len() && balanced(stream, child)
        })
}

fn balanced(stream: &Stream, child: &Range<usize>) -> bool {
    let mut depth: usize = 0;
    for token in &stream.tokens[child.clone()] {
        match token.kind {
            Kind::Open => depth += 1,
            Kind::Close => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            Kind::Leaf => {}
        }
    }
    depth == 0
}

fn push_count(bytes: &mut Vec<u8>, marker: u8, count: usize) {
    bytes.push(marker);
    bytes.extend_from_slice(&(count as u64).to_le_bytes());
}

fn push_bytes(bytes: &mut Vec<u8>, value: &[u8]) {
    bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
    bytes.extend_from_slice(value);
}

mod place;

pub(crate) use place::first_difference;

#[cfg(test)]
mod tests;
