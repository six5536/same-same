//! The check of a range of a whole file: whether both its ends fall between
//! whole things of the file's stream, and whether the region's lines read
//! alone as the file reads them.
//!
//! A range is whole where no leaf and no comment crosses one of its ends,
//! the nodes that hold tokens on both sides of an end hold the range, one
//! inside the other, the tokens inside the range are consecutive children of
//! the innermost of them and cut no child of a group, no reference crosses an
//! end, and no node that holds the range reads its meaning from how its
//! children join. Its lines then read alone as the file reads them where the
//! reading alone gives the file's tokens inside the range, with their
//! comments, marks and groups, inside at most the file's outermost node and
//! the range's parent.

use std::ops::Range;

use crate::{
    Cut,
    reader::Reader,
    stream::{Kind, Stream, Token},
};

/// Why a range isn't whole: what it cuts, and at which of its ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cutting {
    pub cut: Cut,
    pub end: End,
}

/// An end of a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Its first line.
    Start,
    /// Its last line.
    End,
}

/// The tokens of a file's stream inside a whole range, and the nodes that
/// hold them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    /// The tokens, by their indexes, a run of whole children of one node.
    pub tokens: Range<usize>,
    /// The index of the `Open` of each node that holds the run, the
    /// outermost first, the run's parent last.
    pub holders: Vec<usize>,
}

/// Where a span lies against the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lies {
    /// Empty: it decides nothing.
    Nowhere,
    Before,
    Inside,
    After,
    /// Across the given end.
    Across(End),
}

fn lies(span: &Range<usize>, range: &Range<usize>) -> Lies {
    if span.is_empty() {
        Lies::Nowhere
    } else if span.end <= range.start {
        Lies::Before
    } else if span.start >= range.end {
        Lies::After
    } else if range.start <= span.start && span.end <= range.end {
        Lies::Inside
    } else if span.start < range.start {
        Lies::Across(End::Start)
    } else {
        Lies::Across(End::End)
    }
}

/// How many of a node's or a token's places of meaning lie inside the range,
/// before it and after it. A place of meaning is a leaf with a span, or a
/// node with a span that holds no such place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Count {
    before: usize,
    inside: usize,
    after: usize,
}

impl Count {
    fn add(&mut self, other: Count) {
        self.before += other.before;
        self.inside += other.inside;
        self.after += other.after;
    }

    fn outside(self) -> usize {
        self.before + self.after
    }

    fn of(lies: Lies) -> Count {
        match lies {
            Lies::Before => Count {
                before: 1,
                ..Count::default()
            },
            Lies::Inside => Count {
                inside: 1,
                ..Count::default()
            },
            Lies::After => Count {
                after: 1,
                ..Count::default()
            },
            Lies::Nowhere | Lies::Across(_) => Count::default(),
        }
    }
}

/// The tree of a stream's nodes: the `Close` of each `Open`, and the places
/// of meaning that each token holds.
struct Tree {
    /// For each token, the index of the `Close` of its node where it is an
    /// `Open`, and its own index otherwise.
    ends: Vec<usize>,
    /// For each token, the places of meaning of its node or of itself.
    counts: Vec<Count>,
    /// For each `Open`, the places of its node's own text before its first
    /// token, and after its last.
    leading: Vec<Count>,
    trailing: Vec<Count>,
}

/// The tree of a stream against a range, or the cut of a leaf, or of a
/// node's own text, that crosses an end.
fn tree(
    stream: &Stream,
    text: &[u8],
    comments: &[Range<usize>],
    range: &Range<usize>,
) -> Result<Tree, Cutting> {
    let length = stream.tokens.len();
    let mut tree = Tree {
        ends: (0..length).collect(),
        counts: vec![Count::default(); length],
        leading: vec![Count::default(); length],
        trailing: vec![Count::default(); length],
    };
    // The nodes still open, each with the places counted inside it so far.
    let mut open: Vec<(usize, Count)> = Vec::new();
    for (index, token) in stream.tokens.iter().enumerate() {
        let count = match token.kind {
            Kind::Open => {
                open.push((index, Count::default()));
                continue;
            }
            // A leaf lies where its text lies: a value of a node's own whose
            // span holds only whitespace or a comment, such as the kind of a
            // script, lies nowhere.
            Kind::Leaf => match solid(text, comments, token.span.clone())
                .map_or(Lies::Nowhere, |span| lies(&span, range))
            {
                Lies::Across(end) => {
                    return Err(Cutting {
                        cut: Cut::Value,
                        end,
                    });
                }
                lies => Count::of(lies),
            },
            Kind::Close => {
                // A `Close` that closes nothing breaks the stream's shape,
                // which reads as a cut node.
                let Some((start, mut count)) = open.pop() else {
                    return Err(Cutting {
                        cut: Cut::Node,
                        end: End::Start,
                    });
                };
                tree.ends[start] = index;
                for (span, leading) in own_text(stream, text, comments, start, index) {
                    match lies(&span, range) {
                        Lies::Across(end) => {
                            return Err(Cutting {
                                cut: Cut::Node,
                                end,
                            });
                        }
                        lies => {
                            count.add(Count::of(lies));
                            if leading {
                                tree.leading[start].add(Count::of(lies));
                            } else {
                                tree.trailing[start].add(Count::of(lies));
                            }
                        }
                    }
                }
                tree.counts[start] = count;
                count
            }
        };
        if token.kind == Kind::Leaf {
            tree.counts[index] = count;
        }
        if let Some((_, outer)) = open.last_mut() {
            outer.add(count);
        }
    }
    if !open.is_empty() {
        return Err(Cutting {
            cut: Cut::Node,
            end: End::End,
        });
    }
    Ok(tree)
}

/// The own text of the node of the `Open` at `start` and the `Close` at
/// `close`: the text of its `Open` and `Close` before its first token and
/// after its last, without whitespace and comments, such as the `{` and the
/// `}` of an object, the header of a table or the marker of a list item,
/// each as the span from its first byte to its last, and whether it leads
/// the node; the whole text of a node that holds no token with a span, such
/// as `{}` or an alias, which leads it; nothing for a node whose `Open` and
/// `Close` are empty.
fn own_text(
    stream: &Stream,
    text: &[u8],
    comments: &[Range<usize>],
    start: usize,
    close: usize,
) -> Vec<(Range<usize>, bool)> {
    let tokens = &stream.tokens;
    let node = hull(
        [&tokens[start].span, &tokens[close].span]
            .into_iter()
            .filter(|span| !span.is_empty()),
    );
    let content = hull(
        tokens[start + 1..close]
            .iter()
            .map(|token| &token.span)
            .filter(|span| !span.is_empty()),
    );
    let gaps = if node.is_empty() {
        // A node whose `Open` and `Close` are empty has no text of its own,
        // such as the root table of TOML.
        Vec::new()
    } else if content.is_empty() {
        vec![(node, true)]
    } else {
        vec![
            (node.start..content.start.max(node.start), true),
            (
                content.end.min(node.end.max(content.end))..node.end.max(content.end),
                false,
            ),
        ]
    };
    gaps.into_iter()
        .filter_map(|(gap, leading)| solid(text, comments, gap).map(|span| (span, leading)))
        .collect()
}

/// The span from the first byte to the last of a range of the text that is
/// neither whitespace nor in a comment, or none; `comments` holds the spans
/// of the comments in the order of their starts.
fn solid(text: &[u8], comments: &[Range<usize>], gap: Range<usize>) -> Option<Range<usize>> {
    let end = gap.end.min(text.len());
    let start = gap.start.min(end);
    let commented = |at: usize| {
        let before = comments.partition_point(|span| span.start <= at);
        // Two comments never overlap, so only the last that starts at or
        // before the byte can hold it.
        before
            .checked_sub(1)
            .is_some_and(|last| comments[last].contains(&at))
    };
    let solid = |at: &usize| !text[*at].is_ascii_whitespace() && !commented(*at);
    let first = (start..end).find(solid)?;
    let last = (start..end).rev().find(solid)?;
    Some(first..last + 1)
}

/// The smallest range that holds every span, or an empty one.
fn hull<'s>(spans: impl Iterator<Item = &'s Range<usize>>) -> Range<usize> {
    spans.fold(0..0, |hull, span| {
        if hull.is_empty() {
            span.clone()
        } else {
            hull.start.min(span.start)..hull.end.max(span.end)
        }
    })
}

/// The children of a node, or of the top of the stream for none: each as the
/// run of tokens from its first to after its last.
fn children(tree: &Tree, of: Option<usize>, length: usize) -> Vec<Range<usize>> {
    let (start, end) = match of {
        Some(open) => (open + 1, tree.ends[open]),
        None => (0, length),
    };
    let mut found = Vec::new();
    let mut at = start;
    while at < end {
        let next = tree.ends[at] + 1;
        found.push(at..next);
        at = next;
    }
    found
}

// sokf-implements: CMP-11_AC-8
/// The run of a whole file's stream inside a range of its prepared text,
/// where the range is whole by the file's stream alone, or why it isn't;
/// `text` is the prepared text, in which a node's own text lies.
pub(crate) fn whole(
    stream: &Stream,
    text: &[u8],
    range: &Range<usize>,
    reader: &dyn Reader,
) -> Result<Run, Cutting> {
    for comment in &stream.comments {
        if let Lies::Across(end) = lies(&comment.span, range) {
            return Err(Cutting {
                cut: Cut::Comment,
                end,
            });
        }
    }
    let mut comments: Vec<Range<usize>> = stream
        .comments
        .iter()
        .map(|comment| comment.span.clone())
        .collect();
    comments.sort_by_key(|span| span.start);
    let tree = tree(stream, text, &comments, range)?;
    let length = stream.tokens.len();
    // The nodes that hold places of meaning on both sides of an end, which
    // must hold the range, each inside the one before.
    let mut holders: Vec<usize> = Vec::new();
    for (index, token) in stream.tokens.iter().enumerate() {
        let count = tree.counts[index];
        if token.kind != Kind::Open || count.inside == 0 || count.outside() == 0 {
            continue;
        }
        if let Some(last) = holders.last()
            && !(*last < index && tree.ends[index] < tree.ends[*last])
        {
            return Err(Cutting {
                cut: Cut::Node,
                end: crossed(count),
            });
        }
        holders.push(index);
    }
    let parent = holders.last().copied();
    let total = count_of(&tree, &(0..length));
    let siblings = children(&tree, parent, length);
    let inside: Vec<usize> = siblings
        .iter()
        .enumerate()
        .filter(|(_, child)| tree.counts[child.start].inside > 0)
        .map(|(place, _)| place)
        .collect();
    let tokens = match (inside.first(), inside.last()) {
        (Some(first), Some(last)) => siblings[*first].start..siblings[*last].end,
        _ => empty_run(&tree, parent, length),
    };
    let run = count_of(&tree, &tokens);
    // The own text that leads a node that holds the run, such as the first
    // marker of a sequence of YAML, can lie inside the range; the text that
    // ends it, such as a closing bracket, can't.
    let held: usize = holders.iter().map(|open| tree.leading[*open].inside).sum();
    if run.outside() > 0 || run.inside + held != total.inside {
        let closing: usize = holders.iter().map(|open| tree.trailing[*open].inside).sum();
        let end = match parent {
            _ if run.outside() > 0 => crossed(run),
            // The text that ends a node that holds the run, such as a
            // closing bracket, lies after it.
            _ if closing > 0 => End::End,
            Some(parent) => crossed(tree.counts[parent]),
            None => End::Start,
        };
        return Err(Cutting {
            cut: Cut::Node,
            end,
        });
    }
    for group in &stream.groups {
        for child in &group.children {
            let holds = child.start <= tokens.start && tokens.end <= child.end;
            let count = count_of(&tree, child);
            if count.inside > 0 && count.outside() > 0 && !holds {
                return Err(Cutting {
                    cut: Cut::Node,
                    end: crossed(count),
                });
            }
        }
    }
    references(stream, range)?;
    if let Some(open) = holders
        .iter()
        .find(|open| reader.joins(&stream.tokens[**open].value))
    {
        return Err(Cutting {
            cut: Cut::Node,
            end: crossed(tree.counts[*open]),
        });
    }
    Ok(Run { tokens, holders })
}

/// Whether each reference of a stream lies wholly inside the range or wholly
/// outside it, or the end that one crosses: the end where its outer side
/// lies after the range.
fn references(stream: &Stream, range: &Range<usize>) -> Result<(), Cutting> {
    let inside = |span: &Range<usize>| range.contains(&span.start);
    for reference in &stream.references {
        if inside(&reference.from) != inside(&reference.to) {
            let outer = if inside(&reference.from) {
                &reference.to
            } else {
                &reference.from
            };
            let end = if outer.start >= range.end {
                End::End
            } else {
                End::Start
            };
            return Err(Cutting {
                cut: Cut::Reference,
                end,
            });
        }
    }
    Ok(())
}

/// The end that a node or a child crosses: the start where it holds places
/// before the range, and the end otherwise.
fn crossed(count: Count) -> End {
    if count.before > 0 {
        End::Start
    } else {
        End::End
    }
}

/// The places of meaning of a run of tokens that are children of one node,
/// counted at the token that starts each child.
fn count_of(tree: &Tree, run: &Range<usize>) -> Count {
    let mut count = Count::default();
    let mut at = run.start;
    while at < run.end && at < tree.ends.len() {
        count.add(tree.counts[at]);
        at = tree.ends[at] + 1;
    }
    count
}

/// The empty run of a range that holds no place of meaning: before the
/// first child of the parent that lies after the range, or at the parent's
/// end.
fn empty_run(tree: &Tree, parent: Option<usize>, length: usize) -> Range<usize> {
    let at = children(tree, parent, length)
        .iter()
        .find(|child| {
            let count = tree.counts[child.start];
            count.after > 0 && count.before == 0
        })
        .map_or_else(
            || parent.map_or(length, |open| tree.ends[open]),
            |child| child.start,
        );
    at..at
}

/// How a reading alone can wrap the file's run: by no node, or by one or
/// two `Open`s, each with the file's node that it stands for, and the
/// content that the innermost holds. An outer wrapper holds the inner one
/// and leaves of its own, such as the kind of a script, which the reading
/// alone keeps and the check reads no further.
fn wrappers(stream: &Stream, run: &Run, alone: &Stream) -> Vec<(Vec<usize>, Range<usize>)> {
    let length = alone.tokens.len();
    let mut found = vec![(Vec::new(), 0..length)];
    let Some(outer) = node_at(alone, 0) else {
        return found;
    };
    if outer.end != length {
        return found;
    }
    let value = |at: usize| &alone.tokens[at].value;
    let file = |open: usize| &stream.tokens[open].value;
    let (Some(root), Some(parent)) = (run.holders.first(), run.holders.last()) else {
        return found;
    };
    for holder in [*root, *parent] {
        if value(0) == file(holder) && !found.iter().any(|(of, _)| *of == [holder]) {
            found.push((vec![holder], 1..length - 1));
        }
    }
    // The inner wrapper: the one node among the outer one's children.
    let mut inner = None;
    let mut at = 1;
    while at < length - 1 {
        match node_at(alone, at) {
            Some(node) if inner.is_none() => {
                inner = Some(node.clone());
                at = node.end;
            }
            Some(_) => return found,
            None => at += 1,
        }
    }
    if let Some(inner) = inner
        && root != parent
        && value(0) == file(*root)
        && value(inner.start) == file(*parent)
    {
        found.push((vec![*root, *parent], inner.start + 1..inner.end - 1));
    }
    found
}

/// The tokens of the node whose `Open` is at `at`, from it to after its
/// `Close`, or none where no `Open` is there.
fn node_at(stream: &Stream, at: usize) -> Option<Range<usize>> {
    if stream.tokens.get(at)?.kind != Kind::Open {
        return None;
    }
    let mut depth: usize = 0;
    for (index, token) in stream.tokens.iter().enumerate().skip(at) {
        match token.kind {
            Kind::Open => depth += 1,
            Kind::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(at..index + 1);
                }
            }
            Kind::Leaf => {}
        }
    }
    None
}

/// Where a token of a reading alone stands against the file's run: inside
/// it, by its place from the run's start, or on a wrapper, by its depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Wrapper(usize),
    Run(usize),
    End,
}

// sokf-implements: CMP-11_AC-8
/// Whether a reading alone of a whole range's lines gives the file's run, by
/// its tokens, comments, marks and groups, inside at most the file's
/// outermost node and the run's parent.
pub(crate) fn agrees(stream: &Stream, range: &Range<usize>, run: &Run, alone: &Stream) -> bool {
    let inner = run.tokens.len();
    let tokens = |of: &[Token]| -> Vec<(Kind, Box<[u8]>)> {
        of.iter()
            .map(|token| (token.kind, token.value.clone()))
            .collect()
    };
    let file = tokens(&stream.tokens[run.tokens.clone()]);
    wrappers(stream, run, alone)
        .into_iter()
        .any(|(holders, content)| {
            let opens: Vec<usize> = match holders.len() {
                0 => Vec::new(),
                1 => vec![0],
                _ => vec![0, content.start - 1],
            };
            tokens(&alone.tokens[content.clone()]) == file
                && comments(stream, range, run) == alone_comments(alone, &content, inner)
                && marks(stream, run, &holders) == alone_marks(alone, &content, &opens)
                && groups(stream, run) == alone_groups(alone, &content)
        })
}

/// The place of a token of the file against the run.
fn at_run(run: &Run, token: usize) -> At {
    if token >= run.tokens.end {
        At::End
    } else {
        At::Run(token.saturating_sub(run.tokens.start))
    }
}

/// The place of a token of a reading alone against its content.
fn at_alone(content: &Range<usize>, token: usize) -> At {
    if token >= content.end {
        At::End
    } else {
        At::Run(token.saturating_sub(content.start))
    }
}

/// A comment by its text, its anchor's place and its side.
type Placed = (Box<str>, At, bool);

type Comments = Vec<Placed>;

/// The file's comments inside the range, in the order of the text, each
/// with its anchor's place against the run.
fn comments(stream: &Stream, range: &Range<usize>, run: &Run) -> Comments {
    let mut found: Vec<(usize, Placed)> = stream
        .comments
        .iter()
        .filter(|comment| lies(&comment.span, range) == Lies::Inside)
        .map(|comment| {
            let at = if run.tokens.is_empty() {
                At::End
            } else {
                at_run(run, comment.anchor)
            };
            (
                comment.span.start,
                (comment.text.clone(), at, comment.trails),
            )
        })
        .collect();
    found.sort_by_key(|(start, _)| *start);
    found.into_iter().map(|(_, comment)| comment).collect()
}

/// The comments of a reading alone, in the order of the text, each with its
/// anchor's place against the content.
fn alone_comments(alone: &Stream, content: &Range<usize>, inner: usize) -> Comments {
    let mut found: Vec<(usize, Placed)> = alone
        .comments
        .iter()
        .map(|comment| {
            let at = if inner == 0 {
                At::End
            } else {
                at_alone(content, comment.anchor)
            };
            (
                comment.span.start,
                (comment.text.clone(), at, comment.trails),
            )
        })
        .collect();
    found.sort_by_key(|(start, _)| *start);
    found.into_iter().map(|(_, comment)| comment).collect()
}

type Marks = Vec<(usize, At, Box<[u8]>)>;

/// The marks of the file on the run's tokens and on the nodes that the
/// wrappers stand for.
fn marks(stream: &Stream, run: &Run, holders: &[usize]) -> Marks {
    let mut found: Marks = stream
        .marks
        .iter()
        .filter_map(|mark| {
            let at = if run.tokens.contains(&mark.token) {
                At::Run(mark.token - run.tokens.start)
            } else {
                At::Wrapper(holders.iter().position(|open| *open == mark.token)?)
            };
            Some((mark.named.index(), at, mark.value.clone()))
        })
        .collect();
    found.sort();
    found
}

/// The marks of a reading alone, on its content and on the `Open`s of its
/// wrappers, by their depth; a mark on a leaf of a wrapper of its own reads
/// no further.
fn alone_marks(alone: &Stream, content: &Range<usize>, opens: &[usize]) -> Marks {
    let mut found: Marks = alone
        .marks
        .iter()
        .filter_map(|mark| {
            let at = if content.contains(&mark.token) {
                At::Run(mark.token - content.start)
            } else {
                At::Wrapper(opens.iter().position(|open| *open == mark.token)?)
            };
            Some((mark.named.index(), at, mark.value.clone()))
        })
        .collect();
    found.sort();
    found
}

type Groups = Vec<(usize, Vec<(usize, usize)>)>;

/// The groups of the file with two or more children inside the run, each
/// with those children against the run's start.
fn groups(stream: &Stream, run: &Run) -> Groups {
    let mut found: Groups = stream
        .groups
        .iter()
        .filter_map(|group| {
            let children: Vec<(usize, usize)> = group
                .children
                .iter()
                .filter(|child| run.tokens.start <= child.start && child.end <= run.tokens.end)
                .map(|child| (child.start - run.tokens.start, child.end - run.tokens.start))
                .collect();
            (children.len() >= 2).then(|| (group.named.index(), children))
        })
        .collect();
    found.sort();
    found
}

/// The groups of a reading alone with two or more children, each with its
/// children against the content's start; a child on a wrapper reads as
/// out of place.
fn alone_groups(alone: &Stream, content: &Range<usize>) -> Groups {
    let mut found: Groups = alone
        .groups
        .iter()
        .filter(|group| group.children.len() >= 2)
        .map(|group| {
            let children = group
                .children
                .iter()
                .map(|child| {
                    if content.start <= child.start && child.end <= content.end {
                        (child.start - content.start, child.end - content.start)
                    } else {
                        (usize::MAX, usize::MAX)
                    }
                })
                .collect();
            (group.named.index(), children)
        })
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests;
