//! The first place where two streams of meaning differ, on the tree of
//! groups of the canonical form, so that it finds a difference exactly where
//! the two canonical encodings differ.
//!
//! The walk runs in the order of the encoding: the tokens, then the
//! comments, then the marks that the rules don't report. At a group of a
//! named thing it pairs each child with an equal child of the other text,
//! then the rest in the canonical order of their encodings, so that a child
//! that only moved never gives the place.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
};

use super::Tree;
use crate::{
    Named, NamedSet,
    stream::{Kind, Stream, Token},
};

/// An element of a run of tokens: a token outside the groups of the run, or
/// a group, by its node in the tree.
#[derive(Clone, Copy)]
enum Element {
    Token(usize),
    Group(usize),
}

/// The ranges of the prepared texts, one in each, of the first place where
/// two streams differ, whose format reports `named`, or none where they
/// don't differ.
pub(crate) fn first_difference(
    a: &Stream,
    b: &Stream,
    named: NamedSet,
) -> Option<[Range<usize>; 2]> {
    let trees = [Tree::new(a, named), Tree::new(b, named)];
    let walk = Walk { trees };
    walk.run(
        &[0..a.tokens.len(), 0..b.tokens.len()],
        [&walk.trees[0].top, &walk.trees[1].top],
    )
    .or_else(|| {
        // Where the tokens agree, the canonical order of each text's tokens
        // places its comments and marks.
        let orders = [walk.order(0), walk.order(1)];
        walk.comments(named, &orders)
            .or_else(|| walk.marks(named, &orders))
    })
}

struct Walk<'s> {
    trees: [Tree<'s>; 2],
}

/// The children of a group, or the one run of a container without a group,
/// each with the groups in it, and the span of all of them.
struct Children {
    runs: Vec<(Range<usize>, Vec<usize>)>,
    span: Range<usize>,
}

impl Walk<'_> {
    fn stream(&self, side: usize) -> &Stream {
        self.trees[side].stream
    }

    /// The first place in two runs of tokens, each with the groups that it
    /// holds.
    fn run(&self, ranges: &[Range<usize>; 2], nested: [&[usize]; 2]) -> Option<[Range<usize>; 2]> {
        let elements = [
            self.elements(0, ranges[0].clone(), nested[0]),
            self.elements(1, ranges[1].clone(), nested[1]),
        ];
        let length = elements[0].len().max(elements[1].len());
        for index in 0..length {
            let (x, y) = match (elements[0].get(index), elements[1].get(index)) {
                (Some(x), Some(y)) => (*x, *y),
                // A run that ends first gives the empty span at its end.
                (Some(x), None) => return Some([self.span(0, *x), self.end(1, &ranges[1])]),
                (None, Some(y)) => return Some([self.end(0, &ranges[0]), self.span(1, *y)]),
                (None, None) => break,
            };
            match (x, y) {
                (Element::Token(x), Element::Token(y)) => {
                    if !same(&self.stream(0).tokens[x], &self.stream(1).tokens[y]) {
                        return Some([
                            self.span(0, Element::Token(x)),
                            self.span(1, Element::Token(y)),
                        ]);
                    }
                }
                (Element::Group(x), Element::Group(y))
                    if self.trees[0].nodes[x].group.named == self.trees[1].nodes[y].group.named =>
                {
                    if self.trees[0].group(x).bytes != self.trees[1].group(y).bytes {
                        return self.pair(&[self.group(0, x), self.group(1, y)]);
                    }
                }
                (x, y) => {
                    // A group against the tokens of a container that holds
                    // no group, such as an object of one member: those
                    // tokens are one child against the group's children.
                    let lone = |side: usize, other: usize, node: usize| {
                        let (tokens, nested) = self.ungrouped(side, &elements[side][index..])?;
                        let mut children =
                            [self.group(other, node), self.single(side, tokens, nested)];
                        if other == 1 {
                            children.swap(0, 1);
                        }
                        self.pair(&children)
                    };
                    let found = match (x, y) {
                        (Element::Token(_), Element::Group(node)) => lone(0, 1, node),
                        (Element::Group(node), Element::Token(_)) => lone(1, 0, node),
                        _ => None,
                    };
                    return found.or_else(|| Some([self.span(0, x), self.span(1, y)]));
                }
            }
        }
        None
    }

    /// The run of a container's elements from the first of `elements` up to
    /// the `Close` of the container, with the groups in it, such as the
    /// members of an object that holds no group, or none where the
    /// container's `Close` comes first.
    fn ungrouped(&self, side: usize, elements: &[Element]) -> Option<(Range<usize>, Vec<usize>)> {
        let tokens = &self.stream(side).tokens;
        let mut depth = 0_usize;
        let mut nested = Vec::new();
        let mut end = None;
        for element in elements {
            match *element {
                Element::Token(index) => {
                    match tokens[index].kind {
                        Kind::Open => depth += 1,
                        Kind::Close => match depth.checked_sub(1) {
                            Some(less) => depth = less,
                            None => break,
                        },
                        Kind::Leaf => {}
                    }
                    end = Some(index + 1);
                }
                Element::Group(node) => {
                    nested.push(node);
                    end = Some(super::extent(self.trees[side].nodes[node].group).end);
                }
            }
        }
        let start = match elements.first()? {
            Element::Token(index) => *index,
            Element::Group(node) => super::extent(self.trees[side].nodes[*node].group).start,
        };
        Some((start..end?, nested))
    }

    /// The children of a group, each a run of tokens with the groups in it,
    /// and the span of all of them.
    fn group(&self, side: usize, node: usize) -> Children {
        let node_ = &self.trees[side].nodes[node];
        Children {
            runs: node_
                .group
                .children
                .iter()
                .cloned()
                .zip(node_.nested.iter().cloned())
                .collect(),
            span: self.span(side, Element::Group(node)),
        }
    }

    /// One run of tokens, with the groups in it, as the one child of a
    /// container that holds no group.
    fn single(&self, side: usize, tokens: Range<usize>, nested: Vec<usize>) -> Children {
        Children {
            span: self.tokens(side, &tokens),
            runs: vec![(tokens, nested)],
        }
    }

    /// The first place in the children of two groups whose encodings differ:
    /// in the pair of children that comes first in either text, or at the
    /// child that has no pair, against the span of the other text's children.
    fn pair(&self, children: &[Children; 2]) -> Option<[Range<usize>; 2]> {
        let encodings = [
            self.encodings(0, &children[0]),
            self.encodings(1, &children[1]),
        ];
        let firsts = [self.firsts(0, &children[0]), self.firsts(1, &children[1])];
        let pairs = pairs(&encodings, &firsts);
        // The pair whose lower rank as written in either text is the lowest,
        // then whose higher rank is, then whose encodings come first, which
        // reads both texts alike.
        let chosen = pairs.iter().min_by_key(|pair| {
            let ranks = || pair.iter().flatten().copied();
            let low = ranks().min().unwrap_or_default();
            let high = ranks().max().unwrap_or_default();
            let mut texts = [
                pair[0].map(|rank| &encodings[0][rank]),
                pair[1].map(|rank| &encodings[1][rank]),
            ];
            texts.sort();
            (low, high, texts)
        })?;
        let run = |side: usize, rank: usize| children[side].runs[rank].clone();
        match *chosen {
            [Some(x), Some(y)] => {
                let ((range_a, nested_a), (range_b, nested_b)) = (run(0, x), run(1, y));
                let spans = [self.tokens(0, &range_a), self.tokens(1, &range_b)];
                self.run(&[range_a, range_b], [&nested_a, &nested_b])
                    .or(Some(spans))
            }
            [Some(x), None] => Some([self.tokens(0, &run(0, x).0), children[1].span.clone()]),
            [None, Some(y)] => Some([children[0].span.clone(), self.tokens(1, &run(1, y).0)]),
            [None, None] => None,
        }
    }

    /// The first token of each child, in the order of the text.
    fn firsts(&self, side: usize, children: &Children) -> Vec<&Token> {
        let tokens = &self.stream(side).tokens;
        children
            .runs
            .iter()
            .map(|(run, _)| &tokens[run.start])
            .collect()
    }

    /// The encoding of each child, in the order of the text.
    fn encodings(&self, side: usize, children: &Children) -> Vec<Vec<u8>> {
        let tree = &self.trees[side];
        children
            .runs
            .iter()
            .map(|(run, nested)| tree.run(run.clone(), nested).bytes)
            .collect()
    }

    /// The first place in the comments, where the tokens agree: past the
    /// comments that both texts hold at the start and at the end of their
    /// canonical order, a comment whose text differs, or whose anchor differs
    /// where the rules don't report `comment-place`, or that the other text
    /// lacks, which gives there the token of its anchor.
    fn comments(&self, named: NamedSet, orders: &[Vec<usize>; 2]) -> Option<[Range<usize>; 2]> {
        let lists = [
            super::comments(self.stream(0), &super::places(self.stream(0), &orders[0])),
            super::comments(self.stream(1), &super::places(self.stream(1), &orders[1])),
        ];
        let anchors_count = !named.contains(Named::CommentPlace);
        let [first_a, first_b] = first_unequal(&lists[0], &lists[1], |(x, at_x), (y, at_y)| {
            self.stream(0).comments[*x].text == self.stream(1).comments[*y].text
                && (!anchors_count || at_x == at_y)
        })?;
        let comment = |side: usize, index: usize| self.stream(side).comments[index].span.clone();
        match (
            first_a.map(|at| lists[0][at]),
            first_b.map(|at| lists[1][at]),
        ) {
            (Some((x, _)), Some((y, _))) => Some([comment(0, x), comment(1, y)]),
            (Some((x, at)), None) => Some([comment(0, x), self.at(1, &orders[1], at / 2)]),
            (None, Some((y, at))) => Some([self.at(0, &orders[0], at / 2), comment(1, y)]),
            (None, None) => None,
        }
    }

    /// The first place in the marks that the rules don't report, where the
    /// comments agree: past the marks that both texts hold at the start and
    /// at the end of their canonical order, the token of a mark that differs,
    /// or that the other text lacks.
    fn marks(&self, named: NamedSet, orders: &[Vec<usize>; 2]) -> Option<[Range<usize>; 2]> {
        let canonical = [
            super::places(self.stream(0), &orders[0]),
            super::places(self.stream(1), &orders[1]),
        ];
        for of in Named::ALL.iter().copied() {
            if !super::marks_count(of, named) {
                continue;
            }
            let lists = [
                super::marks_of(self.stream(0), of, &canonical[0]),
                super::marks_of(self.stream(1), of, &canonical[1]),
            ];
            let Some([first_a, first_b]) =
                first_unequal(&lists[0], &lists[1], |(at_x, x), (at_y, y)| {
                    at_x == at_y && self.stream(0).marks[*x].value == self.stream(1).marks[*y].value
                })
            else {
                continue;
            };
            // A mark that the other text lacks gives there the token at its
            // canonical place, where the tokens agree.
            let at_a = first_a.map(|at| lists[0][at].0);
            let at_b = first_b.map(|at| lists[1][at].0);
            let (Some(at_a), Some(at_b)) = (at_a.or(at_b), at_b.or(at_a)) else {
                continue;
            };
            return Some([self.at(0, &orders[0], at_a), self.at(1, &orders[1], at_b)]);
        }
        None
    }

    /// The elements of a run of tokens that holds the groups `nested`, in
    /// the order of the text, as the canonical form encodes them.
    fn elements(&self, side: usize, range: Range<usize>, nested: &[usize]) -> Vec<Element> {
        let tree = &self.trees[side];
        let mut elements = Vec::new();
        let mut next = range.start;
        for node in nested {
            let extent = super::extent(tree.nodes[*node].group);
            elements.extend((next..extent.start).map(Element::Token));
            elements.push(Element::Group(*node));
            next = extent.end;
        }
        elements.extend((next..range.end).map(Element::Token));
        elements
    }

    /// The span of an element: a token's, or that of a group's children.
    fn span(&self, side: usize, element: Element) -> Range<usize> {
        match element {
            Element::Token(index) => self.stream(side).tokens[index].span.clone(),
            Element::Group(node) => {
                let extent = super::extent(self.trees[side].nodes[node].group);
                self.tokens(side, &extent)
            }
        }
    }

    /// The span from the first start to the last end of a run of tokens.
    fn tokens(&self, side: usize, run: &Range<usize>) -> Range<usize> {
        let tokens = &self.stream(side).tokens[run.clone()];
        let start = tokens.iter().map(|token| token.span.start).min();
        let end = tokens.iter().map(|token| token.span.end).max();
        match (start, end) {
            (Some(start), Some(end)) => start..end,
            _ => self.end(side, run),
        }
    }

    /// The empty span at the end of the last token of a run, or of the
    /// tokens before it where the run holds none.
    fn end(&self, side: usize, run: &Range<usize>) -> Range<usize> {
        let end = run
            .end
            .checked_sub(1)
            .and_then(|last| self.stream(side).tokens.get(last))
            .map_or(0, |token| token.span.end);
        end..end
    }

    /// The span of the token at a canonical place, or the empty span at the
    /// end of the last token for the end of the text.
    fn at(&self, side: usize, order: &[usize], place: usize) -> Range<usize> {
        match order.get(place) {
            Some(token) => self.stream(side).tokens[*token].span.clone(),
            None => self.end(side, &(0..self.stream(side).tokens.len())),
        }
    }

    /// The index of each token in the canonical order.
    fn order(&self, side: usize) -> Vec<usize> {
        let tree = &self.trees[side];
        tree.run(0..tree.stream.tokens.len(), &tree.top).order
    }
}

/// Whether two tokens mean the same.
fn same(a: &Token, b: &Token) -> bool {
    a.kind == b.kind && a.value == b.value
}

/// The index, in each of two lists, of the first element past the elements
/// that both hold at their start and at their end, none in a list whose
/// elements are all of those, or none at all where the lists are equal.
fn first_unequal<T>(
    a: &[T],
    b: &[T],
    equal: impl Fn(&T, &T) -> bool,
) -> Option<[Option<usize>; 2]> {
    let start = a.iter().zip(b).take_while(|(x, y)| equal(x, y)).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| equal(x, y))
        .count();
    let first = |list: &[T]| (start < list.len() - end).then_some(start);
    match [first(a), first(b)] {
        [None, None] => None,
        firsts => Some(firsts),
    }
}

/// The children of two groups that have no equal child in the other, each
/// by its rank as written, in pairs: first those whose first tokens are
/// equal, such as two values of one key, then the rest in the canonical
/// order of their encodings, and last the children that have no pair.
fn pairs(encodings: &[Vec<Vec<u8>>; 2], firsts: &[Vec<&Token>; 2]) -> Vec<[Option<usize>; 2]> {
    let [lone_a, lone_b] = unpaired(&encodings[0], &encodings[1]);
    // The children of `b` by their first tokens, each list in canonical
    // order, which each child of `a` takes from in canonical order.
    let mut by_first: BTreeMap<(u8, &[u8]), VecDeque<usize>> = BTreeMap::new();
    for y in &lone_b {
        by_first
            .entry(key(firsts[1][*y]))
            .or_default()
            .push_back(*y);
    }
    let mut pairs = Vec::new();
    let mut rest_a = Vec::new();
    for x in lone_a {
        match by_first
            .get_mut(&key(firsts[0][x]))
            .and_then(VecDeque::pop_front)
        {
            Some(y) => pairs.push([Some(x), Some(y)]),
            None => rest_a.push(x),
        }
    }
    let paired: BTreeSet<usize> = pairs.iter().filter_map(|pair| pair[1]).collect();
    let rest_b: Vec<usize> = lone_b.into_iter().filter(|y| !paired.contains(y)).collect();
    let count = rest_a.len().max(rest_b.len());
    pairs.extend((0..count).map(|index| [rest_a.get(index).copied(), rest_b.get(index).copied()]));
    pairs
}

/// The kind and the value of a token, by which two first tokens are equal.
fn key(token: &Token) -> (u8, &[u8]) {
    let kind = match token.kind {
        Kind::Open => 0,
        Kind::Close => 1,
        Kind::Leaf => 2,
    };
    (kind, &token.value)
}

/// The children of two groups that have no equal child in the other, each
/// by its rank as written, in the canonical order of their encodings.
fn unpaired(a: &[Vec<u8>], b: &[Vec<u8>]) -> [Vec<usize>; 2] {
    let sorted = |encodings: &[Vec<u8>]| {
        let mut ranks: Vec<usize> = (0..encodings.len()).collect();
        ranks.sort_by(|x, y| encodings[*x].cmp(&encodings[*y]));
        ranks
    };
    let (sorted_a, sorted_b) = (sorted(a), sorted(b));
    let (mut lone_a, mut lone_b) = (Vec::new(), Vec::new());
    let (mut x, mut y) = (0, 0);
    while x < sorted_a.len() && y < sorted_b.len() {
        match a[sorted_a[x]].cmp(&b[sorted_b[y]]) {
            Ordering::Equal => {
                x += 1;
                y += 1;
            }
            Ordering::Less => {
                lone_a.push(sorted_a[x]);
                x += 1;
            }
            Ordering::Greater => {
                lone_b.push(sorted_b[y]);
                y += 1;
            }
        }
    }
    lone_a.extend_from_slice(&sorted_a[x..]);
    lone_b.extend_from_slice(&sorted_b[y..]);
    [lone_a, lone_b]
}

#[cfg(test)]
mod tests;
