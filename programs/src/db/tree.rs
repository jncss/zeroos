//! Trees of sorted keys, each one with a value: B+trees whose pages are copied to be changed.
//!
//! A tree is known by its first page, which changes with it and has to be saved somewhere: in `Writing::set_root`
//! or in another tree. That of an empty tree is 0. All the leaves are at the same depth, and do not know
//! which one is next: otherwise, copying one would mean copying all of them.

use super::{
    Error, key,
    node::{
        self, Cell, Content, INTERIOR, LEAF, Node, Overflow, interior_cell, key_of, leaf_cell,
        space,
    },
    pages::{Page, PageId, Source, Writing},
};
use alloc::{borrow::Cow, collections::BTreeSet, vec::Vec};

pub const MAX_VALUE: usize = 16 << 20;
/// No tree can be this deep: it goes in circles.
const MAX_DEPTH: usize = 64;

/// Pages of the values that do not fit in a leaf: the next one, of 8 bytes, or 0, and a part of the value.
const OVERFLOW: u8 = 3;
const OVERFLOW_HEADER: usize = 16;

const TOO_DEEP: Error = Error::Corrupt("a tree goes in circles");
const WRONG_OVERFLOW: Error = Error::Corrupt("wrong page of a large value");

/// One of the steps to a leaf: in an interior page, the cell that leads to the next one; in the leaf, that of the key.
#[derive(Clone, Copy)]
struct Step {
    id: PageId,
    index: usize,
}

/// The longest key with pages of this size.
pub fn max_key(page_size: usize) -> usize {
    key::MAX_SIZE.min(page_size / 4)
}

/// Keys and values that take up more than this have the value in other pages.
fn max_inline(page_size: usize) -> usize {
    page_size / 4 + 32
}

/// Checks what has been read from a file, so that the rest can trust it.
pub fn check_page(body: &[u8]) -> Result<(), Error> {
    match body[4] {
        OVERFLOW => Ok(()),
        _ => Node(body).check(),
    }
}

fn load(source: &dyn Source, id: PageId) -> Result<Page, Error> {
    let page = source.page(id)?;
    match page.body()[4] {
        LEAF | INTERIOR => Ok(page),
        _ => Err(Error::Corrupt("wrong page of a tree")),
    }
}

/// Goes down to the leaf where a key should be. Tells whether it is there.
fn find(source: &dyn Source, root: PageId, key: &[u8]) -> Result<(Vec<Step>, bool), Error> {
    let mut path = Vec::new();
    let mut id = root;
    while path.len() < MAX_DEPTH {
        let page = load(source, id)?;
        let node = Node(page.body());
        if node.is_leaf() {
            let (index, is_there) = node.find(key);
            path.push(Step { id, index });
            return Ok((path, is_there));
        }
        let index = node.find_child(key);
        path.push(Step { id, index });
        id = node.child(index);
    }
    Err(TOO_DEEP)
}

pub fn get(source: &dyn Source, root: PageId, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    if root == 0 {
        return Ok(None);
    }
    let (path, is_there) = find(source, root, key)?;
    match path.last() {
        Some(leaf) if is_there => value(source, leaf).map(Some),
        _ => Ok(None),
    }
}

/// Whether a key is there, without reading its value.
pub fn contains(source: &dyn Source, root: PageId, key: &[u8]) -> Result<bool, Error> {
    Ok(root != 0 && find(source, root, key)?.1)
}

fn value(source: &dyn Source, leaf: &Step) -> Result<Vec<u8>, Error> {
    let page = load(source, leaf.id)?;
    match Node(page.body()).content(leaf.index) {
        Content::Here(value) => Ok(value.into()),
        Content::Elsewhere(overflow) => {
            let mut value = Vec::new();
            for_each_part(source, overflow, |_, part| value.extend(part))?;
            Ok(value)
        }
    }
}

/// Goes through the pages of a large value.
fn for_each_part(
    source: &dyn Source,
    overflow: Overflow,
    mut f: impl FnMut(PageId, &[u8]),
) -> Result<(), Error> {
    if !(1..=MAX_VALUE).contains(&overflow.size) {
        return Err(WRONG_OVERFLOW);
    }
    let (mut id, mut left) = (overflow.first, overflow.size);
    while left > 0 {
        let page = source.page(id)?;
        let body = page.body();
        let part = &body[OVERFLOW_HEADER..];
        let part = &part[..left.min(part.len())];
        left -= part.len();
        let next = node::child_of(&body[8..]);
        if body[4] != OVERFLOW || (next == 0) != (left == 0) {
            return Err(WRONG_OVERFLOW);
        }
        f(id, part);
        id = next;
    }
    Ok(())
}

/// Saves a value with its key, instead of the one that there was.
pub fn put(
    writing: &mut Writing,
    root: &mut PageId,
    key: &[u8],
    value: &[u8],
) -> Result<(), Error> {
    let page_size = writing.page_size();
    if key.len() > max_key(page_size) {
        return Err(Error::KeyTooLarge);
    }
    if value.len() > MAX_VALUE {
        return Err(Error::ValueTooLarge);
    }
    writing.make_room()?;
    writing.change(|writing| {
        let cell = match key.len() + value.len() > max_inline(page_size) {
            true => leaf_cell(key, &Content::Elsewhere(write_overflow(writing, value)?)),
            false => leaf_cell(key, &Content::Here(value)),
        };
        if *root == 0 {
            *root = writing.add();
            node::build(writing.edit(*root)?, LEAF, &[cell]);
            return Ok(());
        }
        let (mut path, is_there) = find(writing, *root, key)?;
        own_path(writing, root, &mut path)?;
        let leaf = *path.last().ok_or(TOO_DEEP)?;
        if is_there {
            remove_entry(writing, leaf)?;
        }
        if !node::insert(writing.edit(leaf.id)?, leaf.index, &cell) {
            split(writing, root, &path, leaf.index, cell)
        } else if is_there {
            rebalance(writing, root, &path) // the new value may be shorter
        } else {
            Ok(())
        }
    })
}

/// Returns `false` if the key was not there.
pub fn remove(writing: &mut Writing, root: &mut PageId, key: &[u8]) -> Result<bool, Error> {
    if *root == 0 {
        return Ok(false);
    }
    writing.make_room()?;
    let (mut path, is_there) = find(writing, *root, key)?;
    if !is_there {
        return Ok(false);
    }
    writing.change(|writing| {
        own_path(writing, root, &mut path)?;
        remove_entry(writing, *path.last().ok_or(TOO_DEEP)?)?;
        rebalance(writing, root, &path)
    })?;
    Ok(true)
}

/// Removes everything.
pub fn clear(writing: &mut Writing, root: &mut PageId) -> Result<(), Error> {
    if *root == 0 {
        return Ok(());
    }
    writing.change(|writing| clear_from(writing, *root, 1))?;
    *root = 0;
    Ok(())
}

fn clear_from(writing: &mut Writing, id: PageId, depth: usize) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(TOO_DEEP);
    }
    let page = load(writing, id)?;
    let node = Node(page.body());
    for index in 0..node.count() {
        if !node.is_leaf() {
            clear_from(writing, node.child(index), depth + 1)?;
        } else if let Content::Elsewhere(overflow) = node.content(index) {
            free_overflow(writing, overflow)?;
        }
    }
    writing.free(id)
}

fn write_overflow(writing: &mut Writing, value: &[u8]) -> Result<Overflow, Error> {
    let size = value.len();
    let first = writing.add();
    let (mut id, mut rest) = (first, value);
    loop {
        let room = writing.edit(id)?.len() - OVERFLOW_HEADER;
        let (part, after) = rest.split_at(rest.len().min(room));
        let next = if after.is_empty() { 0 } else { writing.add() };
        let page = writing.edit(id)?;
        page[4] = OVERFLOW;
        page[8..16].copy_from_slice(&next.to_le_bytes());
        page[OVERFLOW_HEADER..][..part.len()].copy_from_slice(part);
        if next == 0 {
            return Ok(Overflow { size, first });
        }
        (id, rest) = (next, after);
    }
}

fn free_overflow(writing: &mut Writing, overflow: Overflow) -> Result<(), Error> {
    let mut pages = Vec::new();
    for_each_part(writing, overflow, |id, _| pages.push(id))?;
    pages.into_iter().try_for_each(|id| writing.free(id))
}

/// Removes an entry of a leaf that can be changed.
fn remove_entry(writing: &mut Writing, leaf: Step) -> Result<(), Error> {
    let page = load(writing, leaf.id)?;
    if let Content::Elsewhere(overflow) = Node(page.body()).content(leaf.index) {
        free_overflow(writing, overflow)?;
    }
    drop(page); // otherwise, it would be copied
    node::remove(writing.edit(leaf.id)?, leaf.index);
    Ok(())
}

/// The same page if it can be changed, or a copy.
fn own(writing: &mut Writing, id: PageId) -> Result<PageId, Error> {
    if writing.is_new(id) {
        return Ok(id);
    }
    let page = load(writing, id)?;
    writing.free(id)?;
    Ok(writing.add_copy(&page))
}

fn own_path(writing: &mut Writing, root: &mut PageId, path: &mut [Step]) -> Result<(), Error> {
    let mut parent: Option<Step> = None;
    for step in path {
        let id = own(writing, step.id)?;
        if id != step.id {
            step.id = id;
            match parent {
                None => *root = id,
                Some(parent) => node::set_child(writing.edit(parent.id)?, parent.index, id),
            }
        }
        parent = Some(*step);
    }
    Ok(())
}

/// Splits the last page of the path, where a cell does not fit at `index`, and tells the one above.
fn split(
    writing: &mut Writing,
    root: &mut PageId,
    path: &[Step],
    index: usize,
    cell: Cell,
) -> Result<(), Error> {
    let (step, parents) = path.split_last().ok_or(TOO_DEEP)?;
    let page = load(writing, step.id)?;
    let node = Node(page.body());
    let (kind, min_count) = (node.kind(), node.min_count());
    let is_last = index == node.count() && is_right_edge(writing, parents)?;
    let mut cells = node.cells();
    cells.insert(index, cell);
    let at = match is_last {
        // With keys that grow, the pages are left full, and not half empty.
        true => cells.len() - min_count,
        false => split_point(&cells, min_count)?,
    };
    let right = writing.add();
    let separator = build_pair(writing, kind, cells, at, step.id, right)?;
    let Some(parent) = parents.last() else {
        *root = writing.add();
        let cells = [interior_cell(&[], step.id), separator];
        node::build(writing.edit(*root)?, INTERIOR, &cells);
        return Ok(());
    };
    match node::insert(writing.edit(parent.id)?, parent.index + 1, &separator) {
        true => Ok(()),
        false => split(writing, root, parents, parent.index + 1, separator),
    }
}

fn is_right_edge(writing: &Writing, path: &[Step]) -> Result<bool, Error> {
    for step in path {
        if step.index + 1 != Node(load(writing, step.id)?.body()).count() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where to split some cells so that the fullest side is as small as possible.
fn split_point(cells: &[Cell], min_count: usize) -> Result<usize, Error> {
    let fullest = |&at: &usize| {
        let (left, right) = cells.split_at(at);
        space(left.iter()).max(space(right.iter()))
    };
    (min_count..=cells.len().saturating_sub(min_count))
        .min_by_key(fullest)
        .ok_or(Error::Corrupt("wrong page of a tree"))
}

/// Writes the first `at` cells in a page and the others in another one. Returns the cell that leads to the second one.
fn build_pair(
    writing: &mut Writing,
    kind: u8,
    mut cells: Vec<Cell>,
    at: usize,
    left: PageId,
    right: PageId,
) -> Result<Cell<'static>, Error> {
    let first = key_of(kind, &cells[at]);
    let separator = match kind {
        LEAF => interior_cell(shortest(key_of(kind, &cells[at - 1]), first)?, right),
        _ => {
            // Its key goes up, and here it is left empty.
            let separator = interior_cell(first, right);
            cells[at] = interior_cell(&[], node::child_of(&cells[at]));
            separator
        }
    };
    for (id, cells) in [(left, &cells[..at]), (right, &cells[at..])] {
        let page = writing.edit(id)?;
        if space(cells.iter()) > Node(page).capacity() {
            return Err(Error::Corrupt("wrong page of a tree"));
        }
        node::build(page, kind, cells);
    }
    Ok(separator)
}

/// The shortest beginning of `right` that goes after `left`.
fn shortest<'a>(left: &[u8], right: &'a [u8]) -> Result<&'a [u8], Error> {
    let equal = left.iter().zip(right).take_while(|(a, b)| a == b).count();
    match left < right {
        true => Ok(&right[..equal + 1]),
        false => Err(Error::Corrupt("the keys are not in order")),
    }
}

/// Sees to the last page of the path when something has been removed from it. If less than a quarter is in use, it
/// is joined with the one next to it, if they fit together.
fn rebalance(writing: &mut Writing, root: &mut PageId, path: &[Step]) -> Result<(), Error> {
    let (step, parents) = path.split_last().ok_or(TOO_DEEP)?;
    let page = load(writing, step.id)?;
    let node = Node(page.body());
    let (kind, capacity) = (node.kind(), node.capacity());
    let is_enough = node.count() >= node.min_count();
    let Some(&parent) = parents.last() else {
        if !is_enough {
            // The tree has a level less, or nothing.
            *root = if node.is_leaf() { 0 } else { node.child(0) };
            writing.free(step.id)?;
        }
        return Ok(());
    };
    if is_enough && node.size() >= capacity / 4 {
        return Ok(());
    }
    let above = load(writing, parent.id)?;
    let above = Node(above.body());
    let mut pair = None;
    for index in [parent.index.wrapping_sub(1), parent.index + 1] {
        if index >= above.count() {
            continue;
        }
        let sibling = Step {
            id: above.child(index),
            index,
        };
        let sibling_page = load(writing, sibling.id)?;
        if Node(sibling_page.body()).kind() != kind {
            return Err(Error::Corrupt("the leaves are not at the same depth"));
        }
        let current = Step {
            index: parent.index,
            ..*step
        };
        let (left, right) = match index < parent.index {
            true => ((sibling, &sibling_page), (current, &page)),
            false => ((current, &page), (sibling, &sibling_page)),
        };
        let cells = join(&left.1, &right.1, above.key(right.0.index));
        if space(cells.iter()) <= capacity {
            return merge(writing, root, parents, left.0, right.0, kind, &cells);
        }
        let cells: Vec<Cell> = cells.into_iter().map(into_owned).collect();
        pair = Some((left.0, right.0, cells));
    }
    match pair {
        // The other one is very full: this one can wait.
        _ if is_enough => Ok(()),
        Some((left, right, cells)) => share(writing, root, parents, left, right, kind, cells),
        None => Err(Error::Corrupt("wrong page of a tree")),
    }
}

fn into_owned(cell: Cell) -> Cell<'static> {
    Cow::Owned(cell.into_owned())
}

/// The cells of two consecutive pages. In those of an interior one, the first key of the second page is that of the
/// cell above.
fn join<'a>(left: &'a Page, right: &'a Page, separator: &[u8]) -> Vec<Cell<'a>> {
    let right = Node(right.body());
    let mut cells = Node(left.body()).cells();
    let middle = cells.len();
    cells.extend(right.cells());
    if !right.is_leaf() {
        cells[middle] = interior_cell(separator, right.child(0));
    }
    cells
}

/// Leaves the cells of two pages in the first one. The indexes are those of the page above.
fn merge(
    writing: &mut Writing,
    root: &mut PageId,
    parents: &[Step],
    left: Step,
    right: Step,
    kind: u8,
    cells: &[Cell],
) -> Result<(), Error> {
    let parent = parents.last().ok_or(TOO_DEEP)?;
    let id = own(writing, left.id)?;
    node::build(writing.edit(id)?, kind, cells);
    writing.free(right.id)?;
    let above = writing.edit(parent.id)?;
    node::set_child(above, left.index, id);
    node::remove(above, right.index);
    rebalance(writing, root, parents)
}

/// Shares out the cells of two pages evenly.
fn share(
    writing: &mut Writing,
    root: &mut PageId,
    parents: &[Step],
    left: Step,
    right: Step,
    kind: u8,
    cells: Vec<Cell>,
) -> Result<(), Error> {
    let parent = parents.last().ok_or(TOO_DEEP)?;
    let min_count = if kind == LEAF { 1 } else { 2 };
    let at = split_point(&cells, min_count)?;
    let (left_id, right_id) = (own(writing, left.id)?, own(writing, right.id)?);
    let separator = build_pair(writing, kind, cells, at, left_id, right_id)?;
    let above = writing.edit(parent.id)?;
    node::set_child(above, left.index, left_id);
    node::remove(above, right.index);
    match node::insert(above, right.index, &separator) {
        true => Ok(()),
        // The new key may be longer.
        false => split(writing, root, parents, right.index, separator),
    }
}

/// Goes through a tree in the order of its keys. It is nowhere until it is told where to go.
pub struct Cursor<'a> {
    source: &'a dyn Source,
    root: PageId,
    /// Empty if it is nowhere. The pages are kept so that they do not have to be looked for again.
    path: Vec<(Page, Step)>,
}

impl<'a> Cursor<'a> {
    pub fn new(source: &'a dyn Source, root: PageId) -> Self {
        Self {
            source,
            root,
            path: Vec::new(),
        }
    }

    pub fn key(&self) -> Option<&[u8]> {
        let (page, step) = self.path.last()?;
        Some(Node(page.body()).key(step.index))
    }

    /// The value of the key. Large ones are read each time.
    pub fn value(&self) -> Result<Option<Vec<u8>>, Error> {
        let leaf = self.path.last();
        leaf.map(|(_, step)| value(self.source, step)).transpose()
    }

    /// Goes to the first key. This one and the others return `false` if there is none.
    pub fn first(&mut self) -> Result<bool, Error> {
        self.restart(true)
    }

    pub fn last(&mut self) -> Result<bool, Error> {
        self.restart(false)
    }

    /// Goes to a key or, if it is not there, to the next one.
    pub fn seek(&mut self, key: &[u8]) -> Result<bool, Error> {
        if !self.go_to(key)? {
            return Ok(false);
        }
        match self.path.last_mut() {
            Some((page, step)) if step.index == Node(page.body()).count() => {
                step.index -= 1;
                self.next()
            }
            _ => Ok(true),
        }
    }

    /// Goes to the last key before this one.
    pub fn seek_before(&mut self, key: &[u8]) -> Result<bool, Error> {
        match self.go_to(key)? {
            true => self.previous(),
            false => Ok(false),
        }
    }

    pub fn next(&mut self) -> Result<bool, Error> {
        self.advance(true)
    }

    pub fn previous(&mut self) -> Result<bool, Error> {
        self.advance(false)
    }

    /// Goes down to where a key should be, which may be after the last one of a leaf.
    fn go_to(&mut self, key: &[u8]) -> Result<bool, Error> {
        self.path.clear();
        if self.root == 0 {
            return Ok(false);
        }
        let (steps, _) = find(self.source, self.root, key)?;
        for step in steps {
            self.path.push((load(self.source, step.id)?, step));
        }
        Ok(true)
    }

    fn restart(&mut self, is_first: bool) -> Result<bool, Error> {
        self.path.clear();
        match self.root {
            0 => Ok(false),
            root => self.descend(root, is_first),
        }
    }

    fn advance(&mut self, is_forward: bool) -> Result<bool, Error> {
        while let Some((page, step)) = self.path.last_mut() {
            let node = Node(page.body());
            let index = match is_forward {
                true => step.index + 1,
                false => step.index.wrapping_sub(1),
            };
            if index < node.count() {
                step.index = index;
                if node.is_leaf() {
                    return Ok(true);
                }
                let child = node.child(index);
                return self.descend(child, is_forward);
            }
            self.path.pop();
        }
        Ok(false)
    }

    /// Goes down to a leaf, along one of the edges.
    fn descend(&mut self, mut id: PageId, is_first: bool) -> Result<bool, Error> {
        while self.path.len() < MAX_DEPTH {
            let page = load(self.source, id)?;
            let node = Node(page.body());
            let index = if is_first { 0 } else { node.count() - 1 };
            let (is_leaf, child) = (node.is_leaf(), node.child(index));
            self.path.push((page, Step { id, index }));
            if is_leaf {
                return Ok(true);
            }
            id = child;
        }
        self.path.clear();
        Err(TOO_DEEP)
    }
}

/// What `check` finds in a tree.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub depth: usize,
    pub entries: usize,
    pub leaves: usize,
    pub interiors: usize,
    pub overflows: usize,
}

/// Checks a whole tree, and adds its pages to `seen`, where none of them can be already.
pub fn check(
    source: &dyn Source,
    root: PageId,
    seen: &mut BTreeSet<PageId>,
) -> Result<Shape, Error> {
    let mut shape = Shape::default();
    if root != 0 {
        check_from(source, root, 1, (&[], None), seen, &mut shape)?;
    }
    Ok(shape)
}

/// The keys have to be from the first limit on, and before the second one.
fn check_from(
    source: &dyn Source,
    id: PageId,
    depth: usize,
    (low, high): (&[u8], Option<&[u8]>),
    seen: &mut BTreeSet<PageId>,
    shape: &mut Shape,
) -> Result<(), Error> {
    const TWICE: Error = Error::Corrupt("a page is used twice");
    const ORDER: Error = Error::Corrupt("the keys are not in order");
    if depth > MAX_DEPTH {
        return Err(TOO_DEEP);
    }
    if !seen.insert(id) {
        return Err(TWICE);
    }
    let page = load(source, id)?;
    let node = Node(page.body());
    for index in 0..node.count() {
        let key = node.key(index);
        let is_first = index == 0;
        let is_right = (is_first || node.key(index - 1) < key)
            && (key >= low || is_first && !node.is_leaf())
            && high.is_none_or(|high| key < high);
        if !is_right {
            return Err(ORDER);
        }
    }
    if !node.is_leaf() {
        shape.interiors += 1;
        for index in 0..node.count() {
            let low = if index == 0 { low } else { node.key(index) };
            let has_next = index + 1 < node.count();
            let high = if has_next {
                Some(node.key(index + 1))
            } else {
                high
            };
            check_from(
                source,
                node.child(index),
                depth + 1,
                (low, high),
                seen,
                shape,
            )?;
        }
        return Ok(());
    }
    if shape.leaves > 0 && shape.depth != depth {
        return Err(Error::Corrupt("the leaves are not at the same depth"));
    }
    shape.depth = depth;
    shape.leaves += 1;
    shape.entries += node.count();
    for index in 0..node.count() {
        if let Content::Elsewhere(overflow) = node.content(index) {
            let mut is_right = true;
            for_each_part(source, overflow, |id, _| {
                is_right &= seen.insert(id);
                shape.overflows += 1;
            })?;
            is_right.then_some(()).ok_or(TWICE)?;
        }
    }
    Ok(())
}
